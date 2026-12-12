//! 50-way single-tenant concurrency + concurrent fleet-delete deadlock proof.

use std::sync::Arc;
use std::time::{Duration, Instant};

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_billing::biller::{Account, Biller as _, Funds};
use afd_billing::ledger::{LedgerBiller, log_lines};
use afd_db::Db;
use afd_db::test_util::mint_id;
use jiff::Timestamp;
use tokio::sync::Barrier;

use super::{Fixture, ask, rated_line, settlement};

const WORKERS: usize = 50;
const BASE_COST_NANOS: i64 = 1_000_000;
const STEP_COST_NANOS: i64 = 10_000;
const INITIAL_POOL_NANOS: i64 = 500_000_000;

fn spawn_concurrent_worker(
    pool: Db,
    biller: Arc<LedgerBiller>,
    barrier: Arc<Barrier>,
    payer: Account,
    target_fleet: Uuid7,
    cost: i64,
    now: Timestamp,
) -> tokio::task::JoinHandle<Duration> {
    tokio::spawn(async move {
        let entry = settlement(
            &payer.tenant,
            &payer.workspace,
            &target_fleet,
            &mint_id(),
            vec![rated_line(0, cost, now)],
        );
        barrier.wait().await;
        assert_eq!(
            biller
                .check(&ask(&payer, 1))
                .await
                .expect("parallel start gate"),
            Funds::Covered
        );
        let started = Instant::now();
        let mut conn = pool.acquire().await.expect("worker conn");
        log_lines(&mut *conn, &Entropy::new(), now, &entry)
            .await
            .expect("direct billing settlement must not deadlock");
        started.elapsed()
    })
}

/// 50 concurrent turn settlements + parallel starts + concurrent fleet delete on
/// ONE tenant wallet conserve exact sum with 0 deadlocks and report latency.
#[tokio::test(flavor = "multi_thread")]
async fn integration_direct_billing_50_concurrent_deductions_and_deadlock_safety() {
    let fixture = Fixture::create(INITIAL_POOL_NANOS).await;
    let doomed_fleet = fixture.add_fleet("doomed-fleet").await;
    let biller = Arc::new(LedgerBiller::new(fixture.pool.clone()));
    let now = Timestamp::now();
    warm_single_line(&fixture, now).await;

    let (expected_spend, latencies) =
        run_concurrent_wave(&fixture, &biller, &doomed_fleet, now).await;
    report_latencies(latencies);
    assert_conservation(&fixture, &biller, expected_spend).await;
    fixture.close().await;
}

async fn warm_single_line(fixture: &Fixture, now: Timestamp) {
    let warmup = settlement(
        &fixture.tenant,
        &fixture.workspace,
        &fixture.fleet,
        &mint_id(),
        vec![rated_line(0, 1, now)],
    );
    log_lines(
        &mut *fixture.pool.acquire().await.expect("warmup conn"),
        &Entropy::new(),
        now,
        &warmup,
    )
    .await
    .expect("warmup line");
}

async fn run_concurrent_wave(
    fixture: &Fixture,
    biller: &Arc<LedgerBiller>,
    doomed_fleet: &Uuid7,
    now: Timestamp,
) -> (i64, Vec<Duration>) {
    let barrier = Arc::new(Barrier::new(WORKERS + 1));
    let mut handles = Vec::with_capacity(WORKERS);
    let mut expected_spend: i64 = 1;
    for i in 0..WORKERS {
        let cost = BASE_COST_NANOS + i64::try_from(i).expect("idx") * STEP_COST_NANOS;
        expected_spend += cost;
        let target_fleet = if i % 5 == 0 {
            doomed_fleet.clone()
        } else {
            fixture.fleet.clone()
        };
        handles.push(spawn_concurrent_worker(
            fixture.pool.clone(),
            Arc::clone(biller),
            Arc::clone(&barrier),
            fixture.payer(),
            target_fleet,
            cost,
            now,
        ));
    }
    let deleter = spawn_fleet_deleter(fixture.pool.clone(), doomed_fleet.clone(), barrier);
    let mut latencies = Vec::with_capacity(WORKERS);
    for handle in handles {
        latencies.push(handle.await.expect("worker panicked"));
    }
    deleter.await.expect("deleter panicked");
    (expected_spend, latencies)
}

fn spawn_fleet_deleter(
    pool: Db,
    fleet: Uuid7,
    barrier: Arc<Barrier>,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        barrier.wait().await;
        let mut conn = pool.acquire().await.expect("delete conn");
        sqlx::query("DELETE FROM fleet.fleets WHERE id = $1")
            .bind(&fleet)
            .execute(&mut *conn)
            .await
            .expect("concurrent fleet delete must not deadlock");
    })
}

#[expect(
    clippy::print_stderr,
    reason = "reports measured Postgres 19 p50/p95/p99 latency for verification logs"
)]
fn report_latencies(mut latencies: Vec<Duration>) {
    latencies.sort_unstable();
    let p50 = latencies[WORKERS / 2].as_secs_f64() * 1000.0;
    let p95 = latencies[(WORKERS * 95) / 100].as_secs_f64() * 1000.0;
    let p99 = latencies[(WORKERS * 99) / 100].as_secs_f64() * 1000.0;
    eprintln!("direct_billing_50_concurrent_latency_ms: p50={p50:.2} p95={p95:.2} p99={p99:.2}");
}

async fn assert_conservation(fixture: &Fixture, biller: &LedgerBiller, expected_spend: i64) {
    let final_balance = biller
        .balance(&fixture.payer())
        .await
        .expect("final balance");
    assert_eq!(
        final_balance.balance.as_i64(),
        INITIAL_POOL_NANOS - expected_spend,
        "exact sum conservation across 50 concurrent single-tenant deductions"
    );
    let (daily_spend, daily_lines): (i64, i64) = sqlx::query_as(
        "SELECT COALESCE(SUM(charged_nanos), 0)::bigint, COALESCE(SUM(line_count), 0)::bigint \
           FROM billing.usage_daily WHERE tenant_id = $1",
    )
    .bind(&fixture.tenant)
    .fetch_one(&mut *fixture.pool.acquire().await.expect("daily conn"))
    .await
    .expect("read usage_daily");
    assert_eq!(daily_spend, expected_spend);
    assert_eq!(daily_lines, i64::try_from(WORKERS + 1).expect("count"));
}
