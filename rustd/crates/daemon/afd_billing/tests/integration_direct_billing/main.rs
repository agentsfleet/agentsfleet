//! Direct atomic billing proofs against live Postgres 19:
//! start-gate fail-closed checks, 50-way single-tenant concurrency + fleet-delete
//! deadlock safety with measured latency, replay idempotency, and soft overdraft.

#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "integration test fails loudly on unmet preconditions"
)]

mod concurrency;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::usage::{LineKind, UsageLine};
use afd_billing::biller::{Account, Ask, Attribution, Biller as _, Funds, Settlement, WorkKey};
use afd_billing::ledger::{LedgerBiller, log_lines};
use afd_billing::price::RatedLine;
use afd_billing::{Nanos, Posture};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{
    FleetSeed, TenantSeed, TestDatabase, WorkspaceSeed, mint_id, unreachable_db,
};
use jiff::Timestamp;

pub(crate) struct Fixture {
    pub(crate) database: TestDatabase,
    pub(crate) admin: Db,
    pub(crate) pool: Db,
    pub(crate) tenant: Uuid7,
    pub(crate) workspace: Uuid7,
    pub(crate) fleet: Uuid7,
}

impl Fixture {
    pub(crate) async fn create(initial_nanos: i64) -> Self {
        let database = TestDatabase::shared();
        let admin = database.open(DbRole::Migrator, &[]).await;
        let pool = database
            .open(DbRole::Api, &[("DATABASE_POOL_SIZE_API", "64")])
            .await;
        let (tenant, workspace, fleet) = (mint_id(), mint_id(), mint_id());
        let mut conn = admin.acquire().await.expect("seed connection");
        TenantSeed::new(&tenant)
            .insert(&mut *conn)
            .await
            .expect("seed tenant");
        WorkspaceSeed::new(&workspace, &tenant)
            .insert(&mut *conn)
            .await
            .expect("seed workspace");
        FleetSeed::new(&fleet, &workspace, &tenant, "active")
            .name("direct-billing-fleet")
            .insert(&mut *conn)
            .await
            .expect("seed fleet");
        sqlx::query(
            "INSERT INTO billing.wallets (tenant_id, balance_nanos, created_at, updated_at) \
             VALUES ($1, $2, now(), now())",
        )
        .bind(&tenant)
        .bind(initial_nanos)
        .execute(&mut *conn)
        .await
        .expect("seed wallet");
        drop(conn);
        Self {
            database,
            admin,
            pool,
            tenant,
            workspace,
            fleet,
        }
    }

    pub(crate) fn payer(&self) -> Account {
        Account {
            tenant: self.tenant.clone(),
            workspace: self.workspace.clone(),
        }
    }

    pub(crate) async fn add_fleet(&self, name: &str) -> Uuid7 {
        let id = mint_id();
        let mut conn = self.pool.acquire().await.expect("fleet connection");
        FleetSeed::new(&id, &self.workspace, &self.tenant, "active")
            .name(name)
            .insert(&mut *conn)
            .await
            .expect("seed extra fleet");
        id
    }

    pub(crate) async fn close(self) {
        let mut conn = self.admin.acquire().await.expect("cleanup conn");
        for table in [
            "DELETE FROM billing.usage_daily WHERE tenant_id = $1",
            "DELETE FROM billing.usage_events WHERE tenant_id = $1",
            "DELETE FROM identity.tenants WHERE id = $1",
        ] {
            sqlx::query(table)
                .bind(&self.tenant)
                .execute(&mut *conn)
                .await
                .expect("cleanup row");
        }
        drop(conn);
        self.pool.close().await;
        self.admin.close().await;
        self.database.cleanup().await;
    }
}

pub(crate) fn settlement(
    tenant: &Uuid7,
    workspace: &Uuid7,
    fleet: &Uuid7,
    run_id: &Uuid7,
    lines: Vec<RatedLine>,
) -> Settlement {
    Settlement {
        work: WorkKey::FleetRun(run_id.clone()),
        payer: Account {
            tenant: tenant.clone(),
            workspace: workspace.clone(),
        },
        attribution: Attribution::Fleet {
            fleet: fleet.clone(),
            fleet_name: "direct-billing-fleet".to_owned(),
            turn_id: mint_id(),
        },
        provider: "anthropic".to_owned(),
        model: "claude-direct".to_owned(),
        posture: Posture::Platform,
        lines,
    }
}

pub(crate) fn rated_line(seq: u32, cost_nanos: i64, now: Timestamp) -> RatedLine {
    RatedLine {
        usage: UsageLine {
            kind: LineKind::Model,
            seq,
            at: now,
            input_tokens: 100,
            cached_input_tokens: 0,
            cache_write_tokens: 0,
            cache_write_5m_tokens: 0,
            cache_write_1h_tokens: 0,
            output_tokens: 50,
            runtime_ms: 0,
        },
        price: None,
        charged: Nanos::from_i64(cost_nanos),
        unpriced_tokens: 0,
    }
}

pub(crate) fn ask(payer: &Account, next: i64) -> Ask {
    Ask {
        work: WorkKey::FleetRun(mint_id()),
        payer: payer.clone(),
        next: Nanos::from_i64(next),
    }
}

/// Start gate refuses zero/negative balance and fails closed on outage.
#[tokio::test(flavor = "multi_thread")]
async fn integration_ledger_biller_start_gate_refuses_exhausted_and_outage() {
    let fixture = Fixture::create(0).await;
    let biller = LedgerBiller::new(fixture.pool.clone());
    let payer = fixture.payer();

    assert!(matches!(
        biller
            .check(&ask(&payer, 1))
            .await
            .expect("zero balance check"),
        Funds::Short { .. }
    ));
    let mut conn = fixture.pool.acquire().await.expect("conn");
    sqlx::query("UPDATE billing.wallets SET balance_nanos = -50 WHERE tenant_id = $1")
        .bind(&fixture.tenant)
        .execute(&mut *conn)
        .await
        .expect("set negative balance");
    drop(conn);
    assert!(matches!(
        biller.check(&ask(&payer, 0)).await.expect("debt check"),
        Funds::Short { .. }
    ));

    let dead = LedgerBiller::new(unreachable_db());
    let outage = dead.check(&ask(&payer, 1)).await;
    assert!(
        outage.is_err(),
        "start gate must fail closed on database outage, got {outage:?}"
    );
    fixture.close().await;
}

/// Replayed `Up::UsageReport` or `commit_report` lines never double-deduct.
#[tokio::test(flavor = "multi_thread")]
async fn integration_replayed_usage_events_never_double_deduct() {
    let fixture = Fixture::create(100_000).await;
    let biller = LedgerBiller::new(fixture.pool.clone());
    let run_id = mint_id();
    let now = Timestamp::now();
    let batch = settlement(
        &fixture.tenant,
        &fixture.workspace,
        &fixture.fleet,
        &run_id,
        vec![
            rated_line(0, 10_000, now),
            rated_line(1, 20_000, now),
            rated_line(2, 5_000, now),
        ],
    );

    let first = log_lines(
        &mut *fixture.pool.acquire().await.expect("first"),
        &Entropy::new(),
        now,
        &batch,
    )
    .await
    .expect("first insert");
    let replay = log_lines(
        &mut *fixture.pool.acquire().await.expect("replay"),
        &Entropy::new(),
        now,
        &batch,
    )
    .await
    .expect("replay insert");

    assert_eq!(first.as_i64(), 35_000);
    assert_eq!(replay.as_i64(), 0, "replayed lines must charge 0");
    assert_eq!(
        biller
            .balance(&fixture.payer())
            .await
            .expect("bal")
            .balance
            .as_i64(),
        65_000
    );
    let (daily_spend, daily_lines): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(charged_nanos), 0)::bigint, COALESCE(SUM(line_count), 0)::bigint \
           FROM billing.usage_daily WHERE tenant_id = $1",
    )
    .bind(&fixture.tenant)
    .fetch_one(&mut *fixture.pool.acquire().await.expect("daily"))
    .await
    .expect("read usage_daily");
    assert_eq!((daily_spend, daily_lines), (35_000, 3));
    fixture.close().await;
}

/// Mid-run exhaustion crossing `balance_nanos <= 0` stamps `exhausted_at`,
/// refuses continuation, and refuses the next start until debt is repaid.
#[tokio::test(flavor = "multi_thread")]
async fn integration_midrun_soft_overdraft_cancels_and_refuses_next_start() {
    let fixture = Fixture::create(500_000_000).await;
    let biller = LedgerBiller::new(fixture.pool.clone());
    let payer = fixture.payer();
    let now = Timestamp::now();

    for _ in 0..3 {
        assert_eq!(
            biller.check(&ask(&payer, 1)).await.expect("start"),
            Funds::Covered
        );
    }
    for _ in 0..3 {
        let s = settlement(
            &fixture.tenant,
            &fixture.workspace,
            &fixture.fleet,
            &mint_id(),
            vec![rated_line(0, 200_000_000, now)],
        );
        log_lines(
            &mut *fixture.pool.acquire().await.expect("settle"),
            &Entropy::new(),
            now,
            &s,
        )
        .await
        .expect("settle");
    }

    let bal = biller
        .balance(&payer)
        .await
        .expect("balance after overdraft");
    assert_eq!(bal.balance.as_i64(), -100_000_000);
    assert!(bal.exhausted_at.is_some());
    assert!(matches!(
        biller.check(&ask(&payer, 1)).await.expect("mid-run check"),
        Funds::Short { .. }
    ));

    sqlx::query(
        "UPDATE billing.wallets SET balance_nanos = balance_nanos + 150000000, exhausted_at = NULL \
          WHERE tenant_id = $1",
    )
    .bind(&fixture.tenant)
    .execute(&mut *fixture.pool.acquire().await.expect("topup"))
    .await
    .expect("top up");
    assert_eq!(
        biller.check(&ask(&payer, 1)).await.expect("after topup"),
        Funds::Covered
    );
    fixture.close().await;
}
