//! Transient reconnect reuse and expired/superseded connection bulk-reap proof.

use af_core::{clock, id::Uuid7};
use af_observability::test_util::Capture as MetricsCapture;
use afd_runner::capacity::authority::Decision;
use jiff::Timestamp;

use super::fixture::{HeartbeatFixture, TEST_RUN_NANOS_PER_SEC};
use super::open_connection;

#[tokio::test]
async fn test_integration_reconnect_preserves_attempts_and_expiry_bulk_reaps() {
    let _guard = super::EXPIRY.lock().await;
    let metrics = MetricsCapture::install();
    let before_reaps = metrics.sum(
        "agentsfleet_connection_reaps_total",
        &[("outcome", "expired"), ("attempts_bucket", "2_8")],
    );
    let fixture = HeartbeatFixture::create(8).await;
    let initial = open_connection(&fixture, None).await;
    let conn_id = initial.authority.connection().clone();
    let attempts = fixture.seed_attempts(&conn_id, 8, 12).await;
    let attempt_ids: Vec<Uuid7> = attempts.iter().map(|(_, run)| run.clone()).collect();
    let fleet_ids: Vec<Uuid7> = attempts.iter().map(|(fleet, _)| fleet.clone()).collect();

    verify_transient_reconnect_reuses_connection(&fixture, &conn_id, &attempt_ids).await;
    verify_expiry_bulk_reaps(&fixture, &conn_id, &attempt_ids, &fleet_ids).await;

    let after_reaps = metrics.sum(
        "agentsfleet_connection_reaps_total",
        &[("outcome", "expired"), ("attempts_bucket", "2_8")],
    );
    assert!(
        after_reaps > before_reaps,
        "agentsfleet_connection_reaps_total must increment (before={before_reaps}, after={after_reaps})"
    );

    verify_clean_restart_supersedes(&fixture).await;
    fixture.cleanup().await;
}

async fn verify_transient_reconnect_reuses_connection(
    fixture: &HeartbeatFixture,
    conn_id: &Uuid7,
    attempt_ids: &[Uuid7],
) {
    let Decision::Allowed(reconnected_prep) = fixture
        .runners
        .prepare_connection(
            &fixture.runner_id,
            fixture.digest.clone(),
            Some(conn_id),
            None,
            clock::now(),
        )
        .await
        .expect("prepare transient reconnect")
    else {
        panic!("expected reconnect allowed");
    };
    assert!(
        reconnected_prep.is_reused(),
        "reconnect within claim window must reuse runner.connections in place"
    );
    assert_eq!(reconnected_prep.connection(), conn_id);

    let Decision::Allowed(reconnected) = fixture
        .runners
        .confirm_heartbeat(reconnected_prep)
        .await
        .expect("confirm transient reconnect")
    else {
        panic!("expected reconnect confirmation");
    };
    assert!(reconnected.reused);
    assert_eq!(reconnected.superseded_connections, Vec::<Uuid7>::new());

    let active_after_reconnect: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM loops.runs WHERE id = ANY($1) AND status = $2 AND active_connection_id = $3",
    )
    .bind(attempt_ids)
    .bind(afd_state::sql::RUN_STATUS_ACTIVE)
    .bind(conn_id)
    .fetch_one(&mut *fixture.db.acquire().await.expect("pooled conn"))
    .await
    .expect("count surviving attempts");
    assert_eq!(
        active_after_reconnect, 8,
        "all 8 attempts must survive transient reconnect without reaping"
    );
}

async fn expire_and_probe_connection(fixture: &HeartbeatFixture, conn_id: &Uuid7) {
    sqlx::query(
        "UPDATE runner.connections \
         SET heartbeat_expires_at = clock_timestamp() - interval '1 second' \
         WHERE id = $1",
    )
    .bind(conn_id)
    .execute(&mut *fixture.db.acquire().await.expect("pooled conn"))
    .await
    .expect("expire host heartbeat");

    let due_probe = fixture
        .runners
        .next_connection_expiry()
        .await
        .expect("probe expired connection");
    assert!(
        due_probe.is_due(),
        "expired open connection must report is_due()=true: {due_probe:?}"
    );
}

async fn verify_expiry_bulk_reaps(
    fixture: &HeartbeatFixture,
    conn_id: &Uuid7,
    attempt_ids: &[Uuid7],
    fleet_ids: &[Uuid7],
) {
    expire_and_probe_connection(fixture, conn_id).await;

    let summary = fixture
        .runners
        .reap_expired_connections(TEST_RUN_NANOS_PER_SEC)
        .await
        .expect("bulk reap expired connection");
    assert!(summary.connections_reaped >= 1);
    assert!(summary.attempts_reaped >= 8);
    for fleet in fleet_ids {
        assert!(summary.fleets.contains(fleet));
    }

    let (expired_billed, released_threads): (i64, i64) = sqlx::query_as(
        "SELECT \
           (SELECT count(*) FROM loops.runs \
             WHERE id = ANY($1) AND status = $2 AND settled_at IS NOT NULL AND billed_at IS NOT NULL), \
           (SELECT count(*) FROM loops.threads \
             WHERE id = ANY($3) AND active_connection_id IS NULL AND run_expires_at < clock_timestamp())",
    )
    .bind(attempt_ids)
    .bind(afd_state::sql::RUN_STATUS_EXPIRED)
    .bind(fleet_ids)
    .fetch_one(&mut *fixture.db.acquire().await.expect("pooled conn"))
    .await
    .expect("verify expired attempts and released threads");
    assert_eq!(expired_billed, 8);
    assert_eq!(released_threads, 8);

    let closed_at: Option<Timestamp> = sqlx::query_scalar::<_, Option<jiff_sqlx::Timestamp>>(
        "SELECT closed_at FROM runner.connections WHERE id = $1",
    )
    .bind(conn_id)
    .fetch_one(&mut *fixture.db.acquire().await.expect("pooled conn"))
    .await
    .expect("read connection closed_at")
    .map(jiff_sqlx::Timestamp::to_jiff);
    assert!(closed_at.is_some());
}

async fn verify_clean_restart_supersedes(fixture: &HeartbeatFixture) {
    let fresh_conn = open_connection(fixture, None).await;
    assert!(!fresh_conn.reused);
    let superseded_attempts = fixture
        .seed_attempts(fresh_conn.authority.connection(), 2, 5)
        .await;
    let restarted = open_connection(fixture, None).await;
    assert_eq!(
        restarted.superseded_connections,
        vec![fresh_conn.authority.connection().clone()]
    );
    let superseded_summary = fixture
        .runners
        .reap_superseded_connections(&restarted.superseded_connections, TEST_RUN_NANOS_PER_SEC)
        .await
        .expect("reap superseded connection");
    assert_eq!(superseded_summary.connections_reaped, 1);
    assert_eq!(
        superseded_summary.attempts_reaped,
        superseded_attempts.len()
    );
}

// Value: protects=a reconnect on another replica can win the race with
// rendering without billing a frame that never reached a writer;
// fails_when=an undelivered attempt remains billable or consumes a retry;
// seam=an issued, still assigning lane and a new confirmed opening.
#[tokio::test]
async fn reconnect_before_writer_handoff_releases_without_charging_or_consuming_a_retry() {
    let _guard = super::EXPIRY.lock().await;
    let fixture = HeartbeatFixture::create(1).await;
    let first = open_connection(&fixture, None).await;
    let connection = first.authority.connection();
    let attempts = fixture.seed_attempts(connection, 1, 5).await;
    let [(fleet, run)] = attempts.as_slice() else {
        panic!("one attempt")
    };
    sqlx::query("UPDATE loops.threads SET status = $1 WHERE id = $2 AND active_run_id = $3")
        .bind(af_core::lane::status::ASSIGNING)
        .bind(fleet)
        .bind(run)
        .execute(&mut *fixture.db.acquire().await.expect("pool"))
        .await
        .expect("assignment still rendering");
    let resumed = open_connection(&fixture, Some(connection)).await;
    for count in [1, 0] {
        let outcome = fixture
            .runners
            .reconcile_opening(&resumed, &[], TEST_RUN_NANOS_PER_SEC)
            .await
            .expect("reconcile")
            .expect("confirmed stream");
        assert_eq!(outcome.attempts_reaped, count);
    }
    let state: (bool, bool, bool) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM loops.threads WHERE id = $1 AND active_run_id IS NULL
                       AND active_connection_id IS NULL),
                EXISTS (SELECT 1 FROM loops.runs WHERE id = $2),
                EXISTS (SELECT 1 FROM billing.usage_events WHERE run_id = $2)",
    )
    .bind(fleet)
    .bind(run)
    .fetch_one(&mut *fixture.db.acquire().await.expect("pool"))
    .await
    .expect("read ownership, retry and billing");
    assert_eq!(state, (true, false, false));
    fixture.cleanup().await;
}
