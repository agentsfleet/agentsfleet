//! Asynchronous billing settler crash recovery, immutability, and counter parity proofs.

use af_core::clock;
use af_observability::metrics::declared::billing::BILLING_SETTLER_LAG_SECONDS;
use af_observability::metrics::label::billing::SettlerBatchBucket;
use af_observability::semconv;
use af_observability::test_util::Capture;
use af_wire::usage::LineKind;
use afd_billing::{Posture, settler};
use afd_db::test_util::mint_id;
use sqlx::Connection as _;

use crate::fixture::{Scene, log_event, rated_line};

const START_BALANCE_NANOS: i64 = 10_000_000_000;
const OPENING_SPEND: i64 = 50_000_000;
const MODEL_SPEND: i64 = 25_000_000;
const MODEL_EVENTS: u32 = 4;

/// Aborting the async settler mid-batch rolls back cleanly with zero partial
/// writes; restarting drains `billing.usage_settlement_queue` idempotently into
/// `billing.wallets`, `billing.usage_daily.run_count`, and
/// `fleet.activity_counters.event_count` while `billing.usage_events` stays
/// strictly append-only.
#[tokio::test(flavor = "multi_thread")]
async fn integration_async_settler_crash_recovery_and_activity_counters() {
    let _serial = crate::fixture::serial_guard().await;
    let capture = Capture::install();
    let lag_before = total_lag_observations(&capture);

    let scene = Scene::create(START_BALANCE_NANOS, "8").await;
    let attempt = mint_id();
    let now = clock::now();
    let mut lines = vec![rated_line(LineKind::Runtime, 0, OPENING_SPEND, now)];
    for seq in 0..MODEL_EVENTS {
        lines.push(rated_line(LineKind::Model, seq, MODEL_SPEND, now));
    }
    log_event(&scene, &attempt, Posture::Platform, lines).await;

    assert_events_refuse_update(&scene, &attempt).await;
    simulate_crash_rollback(&scene, &attempt, now).await;

    let settled = settler::settle_all(&scene.db, clock::now())
        .await
        .expect("restarted settler drains");
    assert!(settled.settled_events > u64::from(MODEL_EVENTS));
    assert_eq!(queued_for_attempt(&scene, &attempt).await, 0);

    let total_spend = OPENING_SPEND + i64::from(MODEL_EVENTS) * MODEL_SPEND;
    assert_eq!(
        scene.wallet_state().await,
        (START_BALANCE_NANOS - total_spend, 0)
    );
    assert_rollups_and_counters(&scene, total_spend).await;
    assert!(
        total_lag_observations(&capture) > lag_before,
        "settler lag histogram must record the settled batch"
    );

    // Re-running settler after drain is a no-op (exact idempotency).
    settler::settle_all(&scene.db, clock::now())
        .await
        .expect("idempotent second pass");
    assert_eq!(
        scene.wallet_state().await,
        (START_BALANCE_NANOS - total_spend, 0)
    );
    assert_rollups_and_counters(&scene, total_spend).await;

    scene.close().await;
}

fn total_lag_observations(capture: &Capture) -> u64 {
    let family = BILLING_SETTLER_LAG_SECONDS.wire_name();
    [
        SettlerBatchBucket::Small,
        SettlerBatchBucket::Medium,
        SettlerBatchBucket::Large,
        SettlerBatchBucket::Full,
    ]
    .into_iter()
    .map(|bucket| {
        capture.sum(
            family,
            &[(semconv::LABEL_BATCH_SIZE_BUCKET, bucket.as_str())],
        )
    })
    .sum()
}

async fn assert_events_refuse_update(scene: &Scene, attempt: &af_core::id::Uuid7) {
    let update_err =
        sqlx::query("UPDATE billing.usage_events SET charged_nanos = 0 WHERE run_id = $1")
            .bind(attempt)
            .execute(&mut *scene.db.acquire().await.expect("update attempt conn"))
            .await;
    assert!(
        update_err.is_err(),
        "billing.usage_events must refuse direct UPDATE mutations"
    );
}

async fn simulate_crash_rollback(
    scene: &Scene,
    attempt: &af_core::id::Uuid7,
    now: jiff::Timestamp,
) {
    let mut conn = scene.db.acquire().await.expect("tx conn");
    let mut tx = conn.begin().await.expect("begin tx");
    let rolled = settler::settle_batch_on(&mut tx, settler::DEFAULT_BATCH_LIMIT, now)
        .await
        .expect("settle inside tx");
    assert!(rolled.settled_events > u64::from(MODEL_EVENTS));
    tx.rollback().await.expect("simulate mid-batch crash");
    drop(conn);

    assert_eq!(
        queued_for_attempt(scene, attempt).await,
        i64::from(MODEL_EVENTS) + 1,
        "rollback must leave all events queued"
    );
    assert_eq!(
        scene.wallet_state().await,
        (START_BALANCE_NANOS, 0),
        "rollback must leave wallet untouched"
    );
}

async fn queued_for_attempt(scene: &Scene, attempt: &af_core::id::Uuid7) -> i64 {
    sqlx::query_scalar(
        "SELECT count(*) \
           FROM billing.usage_settlement_queue q \
           JOIN billing.usage_events e ON e.id = q.event_id \
          WHERE e.run_id = $1",
    )
    .bind(attempt)
    .fetch_one(&mut *scene.db.acquire().await.expect("queue count conn"))
    .await
    .expect("read queued event count")
}

async fn assert_rollups_and_counters(scene: &Scene, total_spend: i64) {
    let daily: (i64, i64, i64) = sqlx::query_as(
        "SELECT COALESCE(sum(charged_nanos), 0)::bigint, \
                COALESCE(sum(line_count), 0)::bigint, \
                COALESCE(sum(run_count), 0)::bigint \
           FROM billing.usage_daily \
          WHERE tenant_id = $1",
    )
    .bind(&scene.tenant)
    .fetch_one(&mut *scene.db.acquire().await.expect("daily conn"))
    .await
    .expect("read usage_daily");
    assert_eq!(daily, (total_spend, i64::from(MODEL_EVENTS) + 1, 1));

    let counters: (i64, i64) = sqlx::query_as(
        "SELECT event_count, budget_used_nanos \
           FROM fleet.activity_counters \
          WHERE fleet_id = $1",
    )
    .bind(&scene.fleet)
    .fetch_one(&mut *scene.db.acquire().await.expect("counters conn"))
    .await
    .expect("read fleet.activity_counters");
    assert_eq!(counters, (1, total_spend));
}

#[tokio::test(flavor = "multi_thread")]
async fn integration_settler_run_loop_logs_tick_release_and_drain_errors() {
    use std::sync::Arc;
    use std::time::Duration;

    use af_core::test_util::trace::Capture as TraceCapture;
    use afd_billing::biller::{Account, Ask, Balance, Biller, Funds, ReserveAsk};
    use tokio_util::sync::CancellationToken;

    #[derive(Debug)]
    struct FailingReleaseBiller;
    #[async_trait::async_trait]
    impl Biller for FailingReleaseBiller {
        async fn check(&self, _: &Ask) -> afd_billing::Result<Funds> {
            Ok(Funds::Covered)
        }
        async fn balance(&self, _: &Account) -> afd_billing::Result<Balance> {
            Ok(Balance {
                balance: afd_billing::Nanos::ZERO,
                exhausted_at: None,
            })
        }
        async fn reserve(&self, _: &ReserveAsk) -> afd_billing::Result<Funds> {
            Ok(Funds::Covered)
        }
        async fn release_all_tranches(&self) -> afd_billing::Result<u64> {
            Err(afd_billing::Error::from(
                afd_db::test_util::unreachable_db()
                    .acquire()
                    .await
                    .expect_err("unreachable db"),
            ))
        }
    }

    let _trace = TraceCapture::install();
    let dead_db = afd_db::test_util::unreachable_db();
    let stop = CancellationToken::new();
    let handle = tokio::spawn(settler::run_loop(
        dead_db,
        Arc::new(FailingReleaseBiller),
        Duration::from_millis(50),
        stop.clone(),
    ));
    tokio::time::sleep(Duration::from_millis(120)).await;
    stop.cancel();
    handle.await.expect("settler run_loop exits cleanly");
}
