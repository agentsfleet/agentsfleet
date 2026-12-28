//! Statement, round-trip, pool-checkout, and invariant proofs for mid-run usage
//! reporting (`RunService::record_usage_report`).
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::time::Duration;

use af_core::{clock, id::Uuid7};
use af_wire::usage::RequestUsage;
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{self, Ran, Window, transactions_begun};
use afd_fleet::run::RunService;

use crate::report_seed::{Held, held_in};
use crate::support::Fixtures;

#[path = "test_integration_usage_report_cost/durable_task.rs"]
mod durable_task;
#[path = "test_integration_usage_report_cost/edge_paths.rs"]
mod edge_paths;

const READ_TX_CONTROL: &str = "SELECT COALESCE(sum(calls), 0)::bigint FROM pg_stat_statements \
       WHERE dbid = (SELECT oid FROM pg_database WHERE datname = current_database()) \
         AND toplevel \
         AND query ~* '^\\s*(BEGIN|START TRANSACTION|COMMIT|END|ROLLBACK|SAVEPOINT|RELEASE|ABORT)\\y' \
         AND userid <> (SELECT oid FROM pg_roles WHERE rolname = current_user)";

struct MeasuredReport {
    recorded_through: Option<u32>,
    acquires: u64,
    tx_begun: u64,
    tx_ctl: u64,
    ran: Ran,
}

async fn tx_control_calls(owner: &Db) -> u64 {
    let mut connection = owner
        .acquire()
        .await
        .expect("the counter must reach its database");
    let calls: i64 = sqlx::query_scalar(sqlx::AssertSqlSafe(READ_TX_CONTROL))
        .persistent(false)
        .fetch_one(&mut *connection)
        .await
        .expect("pg_stat_statements must answer");
    u64::try_from(calls).unwrap_or(0)
}

const fn line(seq: u32, at: jiff::Timestamp) -> RequestUsage {
    RequestUsage {
        seq,
        at,
        input_tokens: 400,
        cached_input_tokens: 50,
        cache_write_tokens: 0,
        cache_write_5m_tokens: 0,
        cache_write_1h_tokens: 0,
        output_tokens: 100,
    }
}

async fn count_model_lines(db: &Db, run_id: &Uuid7) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) FROM billing.usage_events WHERE run_id = $1 AND kind = 'model'",
    )
    .bind(run_id)
    .fetch_one(&mut *db.acquire().await.expect("db"))
    .await
    .expect("count model lines")
}

async fn measure_usage_report(
    owner: &Db,
    db: &Db,
    plane: &RunService,
    (runner, run_id, fence): (&Uuid7, &Uuid7, u64),
    lines: &[RequestUsage],
    now: jiff::Timestamp,
) -> MeasuredReport {
    let acq_before = db.acquires();
    let tx_before = transactions_begun(owner).await;
    let tx_ctl_before = tx_control_calls(owner).await;
    let window = Window::open(owner).await;
    let recorded_through = plane
        .record_usage_report(runner, run_id, fence, lines, now)
        .await
        .expect("measured usage report succeeds");
    let ran = window.close().await;
    MeasuredReport {
        recorded_through,
        acquires: db.acquires() - acq_before,
        tx_begun: transactions_begun(owner).await - tx_before,
        tx_ctl: tx_control_calls(owner).await - tx_ctl_before,
        ran,
    }
}

async fn assert_byok_usage_cost(owner: &Db, held: &Held, plane: &RunService) {
    let run_id = &held.issued.run_id;
    let fence = held.fence.as_u64();
    sqlx::query("UPDATE loops.runs SET posture = 'self_managed' WHERE id = $1")
        .bind(run_id)
        .execute(&mut *held.fixtures.database.acquire().await.expect("conn"))
        .await
        .expect("switch posture to self_managed");

    for seq in [2_u32, 3_u32] {
        let m = measure_usage_report(
            owner,
            &held.fixtures.database,
            plane,
            (&held.runner, run_id, fence),
            &[line(seq, held.now)],
            held.now,
        )
        .await;
        assert_eq!(m.recorded_through, Some(seq));
        assert_eq!(m.acquires, 1);
        assert_eq!(m.ran.total(), 2, "{:?}", m.ran.statements());
        assert_eq!((m.tx_begun, m.tx_ctl), (1, 2));
        assert_eq!(m.ran.calls_containing("billing.wallets"), 0);
        assert_eq!(m.ran.calls_containing("fleet.tasks"), 0);
    }

    let empty = measure_usage_report(
        owner,
        &held.fixtures.database,
        plane,
        (&held.runner, run_id, fence),
        &[],
        held.now,
    )
    .await;
    assert_eq!(empty.recorded_through, Some(3));
    assert_eq!(empty.acquires, 1);
    assert_eq!(empty.ran.total(), 1, "{:?}", empty.ran.statements());
    assert_eq!((empty.tx_begun, empty.tx_ctl), (0, 0));
}

// Value: protects=mid-run plain-chat usage reporting uses 1 pool checkout,
// 3 SQL statements (5 RTs) on warm Platform, 2 SQL (4 RTs) on BYOK, and 2 SQL
// (2 RTs, 0 tx) on empty Platform reports with 0 fleet.tasks lock/record calls;
// fails_when=select/original_request_owner re-split, fleet.tasks locks run on
// non-task runs, SELECT MAX(seq) splits out, or funds_cover_at checks out a
// second connection; why_new=guards single-connection mid-run usage accounting;
// seam=pg_stat_statements + per-pool Db::acquires().
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_usage_report_plain_chat_platform_and_byok_cost() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    statements::install(&owner).await;
    let held = held_in(fixtures).await;
    held.fixtures
        .seed_model_rate(crate::seed::PROVIDER, crate::seed::MODEL)
        .await;
    let plane = held.fixtures.plane();
    let run_id = &held.issued.run_id;
    let fence = held.fence.as_u64();

    // Cold Platform price-book miss rolls back, releases connection, loads pricing, and records seq 0.
    let first = plane
        .record_usage_report(&held.runner, run_id, fence, &[line(0, held.now)], held.now)
        .await
        .expect("cold warmup seq 0");
    assert_eq!(first, Some(0));

    // Warm Platform mid-run report stays within 1 acquire, 3 SQL statements, and 5 round trips.
    let warm = measure_usage_report(
        &owner,
        &held.fixtures.database,
        &plane,
        (&held.runner, run_id, fence),
        &[line(1, held.now)],
        clock::after(held.now, Duration::from_secs(1)),
    )
    .await;
    assert_eq!(warm.recorded_through, Some(1));
    assert_eq!(warm.acquires, 1, "{:?}", warm.ran.statements());
    assert_eq!(warm.ran.total(), 3, "{:?}", warm.ran.statements());
    assert_eq!((warm.tx_begun, warm.tx_ctl), (1, 2));
    assert_eq!(warm.ran.calls_containing("fleet.tasks"), 0);
    assert_eq!(warm.ran.calls_containing("SELECT MAX(seq)"), 0);
    assert_eq!(warm.ran.calls_containing("billing.wallets"), 1);

    // Idempotent replay of seq 1 keeps 1 acquire / 3 SQL and writes no duplicate row.
    let replay = measure_usage_report(
        &owner,
        &held.fixtures.database,
        &plane,
        (&held.runner, run_id, fence),
        &[line(1, held.now)],
        held.now,
    )
    .await;
    assert_eq!(replay.recorded_through, Some(1));
    assert_eq!(replay.acquires, 1);
    assert_eq!(replay.ran.total(), 3, "{:?}", replay.ran.statements());
    assert_eq!(count_model_lines(&held.fixtures.database, run_id).await, 2);

    // Empty Platform report on warm cache uses 1 acquire, 2 SQL statements, and 0 transactions.
    let empty = measure_usage_report(
        &owner,
        &held.fixtures.database,
        &plane,
        (&held.runner, run_id, fence),
        &[],
        held.now,
    )
    .await;
    assert_eq!(empty.recorded_through, Some(1));
    assert_eq!(empty.acquires, 1);
    assert_eq!(empty.ran.total(), 2, "{:?}", empty.ran.statements());
    assert_eq!((empty.tx_begun, empty.tx_ctl), (0, 0));

    assert_byok_usage_cost(&owner, &held, &plane).await;

    owner.close().await;
    held.fixtures.cleanup().await;
}

// Value: protects=an unreadable price catalogue on cold miss fails open:
// usage lines are still recorded unpriced and funds_cover_at admits the run;
// fails_when=cold-miss price failure aborts usage recording or fails closed;
// seam=isolated DB with SELECT revoked on model.platform_model_prices.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_usage_report_cold_catalogue_outage_fails_open() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    let held = held_in(fixtures).await;
    sqlx::query("REVOKE SELECT ON model.platform_model_prices FROM api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("revoke price read");
    let plane = held.fixtures.plane();

    let recorded = plane
        .record_usage_report(
            &held.runner,
            &held.issued.run_id,
            held.fence.as_u64(),
            &[line(0, held.now)],
            held.now,
        )
        .await
        .expect("catalogue outage fails open and logs tokens unpriced");
    assert_eq!(recorded, Some(0));
    assert_eq!(
        count_model_lines(&held.fixtures.database, &held.issued.run_id).await,
        1
    );

    let empty = plane
        .record_usage_report(
            &held.runner,
            &held.issued.run_id,
            held.fence.as_u64(),
            &[],
            held.now,
        )
        .await
        .expect("empty report also fails open on catalogue outage");
    assert_eq!(empty, Some(0));

    owner.close().await;
    held.fixtures.cleanup().await;
}
