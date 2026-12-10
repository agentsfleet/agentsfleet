//! Shared live-Postgres fixture for credit-tranche, hold, and settler tests.

use std::sync::OnceLock;

use af_core::{clock, id::Uuid7};
use af_crypto::entropy::Entropy;
use af_wire::usage::{LineKind, UsageLine};
use afd_billing::biller::{Account, Attribution, Settlement, WorkKey};
use afd_billing::price::RatedLine;
use afd_billing::{Nanos, Posture, TrancheBiller, TrancheConfig};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{FleetSeed, TenantSeed, TestDatabase, WalletSeed, mint_id};
use jiff::Timestamp;
use tokio::sync::{Mutex, MutexGuard};

/// Serializes credit-tranche integration tests that call global `settler::settle_all`
/// and read global metric counters on the shared test database.
pub(crate) async fn serial_guard() -> MutexGuard<'static, ()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(())).lock().await
}

pub(crate) const FLEET_NAME: &str = "tranche-test-fleet";
pub(crate) const PROVIDER: &str = "anthropic";
pub(crate) const MODEL: &str = "tranche-test-model";

pub(crate) struct Scene {
    pub(crate) db: Db,
    pub(crate) tenant: Uuid7,
    pub(crate) workspace: Uuid7,
    pub(crate) fleet: Uuid7,
}

impl Scene {
    pub(crate) async fn create(balance_nanos: i64, pool_size: &str) -> Self {
        let db = TestDatabase::shared()
            .open(DbRole::Api, &[("DATABASE_POOL_SIZE_API", pool_size)])
            .await;
        let tenant = mint_id();
        let workspace = mint_id();
        let fleet = mint_id();
        let mut conn = db.acquire().await.expect("pooled api connection");
        TenantSeed::new(&tenant)
            .insert(&mut *conn)
            .await
            .expect("seed tenant");
        WorkspaceSeed::new(&workspace, &tenant)
            .insert(&mut *conn)
            .await
            .expect("seed workspace");
        FleetSeed::new(&fleet, &workspace, &tenant, "active")
            .name(FLEET_NAME)
            .insert(&mut *conn)
            .await
            .expect("seed fleet");
        WalletSeed::new(&tenant, balance_nanos)
            .insert(&mut *conn)
            .await
            .expect("seed wallet");
        drop(conn);
        Self {
            db,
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

    pub(crate) fn replica(&self, config: TrancheConfig) -> TrancheBiller {
        TrancheBiller::new(self.db.clone(), mint_id(), config, Entropy::new())
    }

    pub(crate) async fn wallet_state(&self) -> (i64, i64) {
        sqlx::query_as(
            "SELECT balance_nanos, reserved_nanos FROM billing.wallets WHERE tenant_id = $1",
        )
        .bind(&self.tenant)
        .fetch_one(&mut *self.db.acquire().await.expect("wallet read conn"))
        .await
        .expect("read wallet balance and reserved_nanos")
    }

    pub(crate) async fn close(self) {
        self.db.close().await;
    }
}

use afd_db::test_util::WorkspaceSeed;

pub(crate) fn rated_line(kind: LineKind, seq: u32, charged: i64, at: Timestamp) -> RatedLine {
    RatedLine {
        usage: UsageLine {
            kind,
            seq,
            at,
            input_tokens: if kind == LineKind::Model { 100 } else { 0 },
            cached_input_tokens: 0,
            cache_write_tokens: 0,
            cache_write_5m_tokens: 0,
            cache_write_1h_tokens: 0,
            output_tokens: if kind == LineKind::Model { 50 } else { 0 },
            runtime_ms: if kind == LineKind::Runtime { 1_000 } else { 0 },
        },
        price: None,
        charged: Nanos::from_i64(charged),
        unpriced_tokens: 0,
    }
}

pub(crate) async fn log_event(
    scene: &Scene,
    attempt_id: &Uuid7,
    posture: Posture,
    lines: Vec<RatedLine>,
) -> Nanos {
    let settlement = Settlement {
        work: WorkKey::FleetRun(attempt_id.clone()),
        payer: scene.payer(),
        attribution: Attribution::Fleet {
            fleet: scene.fleet.clone(),
            fleet_name: FLEET_NAME.to_owned(),
            turn_id: mint_id(),
        },
        provider: PROVIDER.to_owned(),
        model: MODEL.to_owned(),
        posture,
        lines,
    };
    afd_billing::ledger::log_lines(
        &mut *scene.db.acquire().await.expect("log conn"),
        &Entropy::new(),
        clock::now(),
        &settlement,
    )
    .await
    .expect("log usage event")
}
