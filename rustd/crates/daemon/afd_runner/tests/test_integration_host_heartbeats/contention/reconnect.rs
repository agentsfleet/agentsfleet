//! Simultaneous reconnects can settle one lost run only once.
use af_core::id::Uuid7;

use super::super::{
    EXPIRY,
    fixture::{HeartbeatFixture, TEST_RUN_NANOS_PER_SEC},
    open_connection,
};
use super::WORKERS;

// Value: protects=attempts lost in transit cannot live on unrelated host heartbeats;
// fails_when=an unregistered assignment stays active, a live one expires or a retry rebills;
// seam=confirmed reconnect, real run and lane rows and the billing ledger.
#[tokio::test]
async fn reconnect_recovers_only_missing_attempts_and_bills_once() {
    let _guard = EXPIRY.lock().await;
    let fixture = HeartbeatFixture::create(2).await;
    let first = open_connection(&fixture, None).await;
    let connection = first.authority.connection();
    let attempts = fixture.seed_attempts(connection, 2, 5).await;
    let [(kept_fleet, kept), (lost_fleet, lost)] = attempts.as_slice() else {
        panic!("two attempts")
    };
    let stale = open_connection(&fixture, Some(connection)).await;
    let current = open_connection(&fixture, Some(connection)).await;
    let live = std::slice::from_ref(kept);
    assert!(
        fixture
            .runners
            .reconcile_opening(&stale, live, TEST_RUN_NANOS_PER_SEC)
            .await
            .expect("check stale snapshot")
            .is_none()
    );
    race_reconnects(&fixture.runners, &current, kept, kept_fleet, lost_fleet).await;
    let (retained, released, billed, priced): (bool, bool, i64, bool) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM loops.threads WHERE id = $1 AND active_run_id = $2
                       AND active_connection_id = $3),
                EXISTS(SELECT 1 FROM loops.threads WHERE id = $4 AND active_run_id IS NULL
                       AND active_connection_id IS NULL),
                (SELECT count(*) FROM billing.usage_events WHERE run_id = $5),
                EXISTS(SELECT 1 FROM billing.usage_events WHERE run_id = $5
                       AND runtime_ms >= 5000 AND charged_nanos = runtime_ms * $6 / 1000)",
    )
    .bind(kept_fleet)
    .bind(kept)
    .bind(connection)
    .bind(lost_fleet)
    .bind(lost)
    .bind(TEST_RUN_NANOS_PER_SEC)
    .fetch_one(&mut *fixture.db.acquire().await.expect("pool"))
    .await
    .expect("read attempt ownership and usage");
    assert_eq!((retained, released, billed, priced), (true, true, 1, true));
    fixture.cleanup().await;
}

async fn race_reconnects(
    runners: &afd_runner::Runners,
    current: &afd_runner::capacity::authority::Confirmed,
    kept: &Uuid7,
    kept_fleet: &Uuid7,
    lost_fleet: &Uuid7,
) {
    let start = std::sync::Arc::new(tokio::sync::Barrier::new(WORKERS));
    let mut joins = tokio::task::JoinSet::new();
    for _ in 0..WORKERS {
        let start = std::sync::Arc::clone(&start);
        let runners = runners.clone();
        let confirmed = current.clone();
        let live = [kept.clone()];
        joins.spawn(async move {
            start.wait().await;
            runners
                .reconcile_opening(&confirmed, &live, TEST_RUN_NANOS_PER_SEC)
                .await
                .expect("concurrent reconnect")
                .expect("confirmed stream")
        });
    }
    let mut total = 0;
    while let Some(join) = joins.join_next().await {
        let result = join.expect("reconciliation worker");
        assert_eq!(result.connections_reaped, 0);
        assert_eq!(
            result.fleets.contains(lost_fleet),
            result.attempts_reaped == 1
        );
        assert!(!result.fleets.contains(kept_fleet));
        total += result.attempts_reaped;
    }
    assert_eq!(total, 1);
}
