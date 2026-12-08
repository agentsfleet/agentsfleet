//! Transient reconnect reuse and expired/superseded connection bulk-reap proof.

use af_core::{clock, id::Uuid7};
use af_observability::test_util::Capture as MetricsCapture;
use afd_runner::capacity::authority::Decision;
use jiff::Timestamp;

use super::fixture::{LeaseFixture, TEST_RUN_NANOS_PER_SEC};

#[tokio::test]
async fn integration_reconnect_preserves_attempts_and_expiry_bulk_reaps() {
    let metrics = MetricsCapture::install();
    let before_reaps = metrics.sum(
        "agentsfleet_connection_reaps_total",
        &[("outcome", "expired"), ("attempts_bucket", "2_8")],
    );
    let fixture = LeaseFixture::create(8).await;
    let now = clock::now();

    let Decision::Allowed(prepared) = fixture
        .runners
        .prepare_connection(&fixture.runner_id, fixture.digest.clone(), None, None, now)
        .await
        .expect("prepare initial connection")
    else {
        panic!("expected prepared initial connection");
    };
    let Decision::Allowed(initial) = fixture
        .runners
        .confirm_lease(prepared, 8)
        .await
        .expect("confirm initial connection")
    else {
        panic!("expected confirmed initial connection");
    };
    let conn_id = initial.authority.connection().clone();
    let attempts = fixture.seed_attempts(&conn_id, 8, 12).await;
    let attempt_ids: Vec<Uuid7> = attempts.iter().map(|(_, run)| run.clone()).collect();
    let fleet_ids: Vec<Uuid7> = attempts.iter().map(|(fleet, _)| fleet.clone()).collect();

    // Transient reconnect within 7s presenting existing connection_id reuses the row in place.
    let Decision::Allowed(reconnected_prep) = fixture
        .runners
        .prepare_connection(
            &fixture.runner_id,
            fixture.digest.clone(),
            Some(&conn_id),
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
        "reconnect within lease window must reuse runner.connections in place"
    );
    assert_eq!(reconnected_prep.connection(), &conn_id);

    let Decision::Allowed(reconnected) = fixture
        .runners
        .confirm_lease(reconnected_prep, 0)
        .await
        .expect("confirm transient reconnect")
    else {
        panic!("expected reconnect confirmation");
    };
    assert!(reconnected.reused);
    assert!(reconnected.superseded_connections.is_empty());

    let active_after_reconnect: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM exec.attempts WHERE id = ANY($1) AND status = $2 AND active_conn_id = $3",
    )
    .bind(&attempt_ids)
    .bind(afd_state::sql::RUN_STATUS_ACTIVE)
    .bind(&conn_id)
    .fetch_one(&mut *fixture.db.acquire().await.expect("pooled conn"))
    .await
    .expect("count surviving attempts");
    assert_eq!(
        active_after_reconnect, 8,
        "all 8 attempts must survive transient reconnect without reaping"
    );

    // Expire the host lease and bulk-reap all 8 attempts in one transaction.
    sqlx::query(
        "UPDATE runner.connections \
         SET lease_expires_at = clock_timestamp() - interval '1 second' \
         WHERE id = $1",
    )
    .bind(&conn_id)
    .execute(&mut *fixture.db.acquire().await.expect("pooled conn"))
    .await
    .expect("expire host lease");

    let summary = fixture
        .runners
        .reap_expired_connections(TEST_RUN_NANOS_PER_SEC)
        .await
        .expect("bulk reap expired connection");
    assert!(
        summary.connections_reaped >= 1,
        "expired connection must be reaped"
    );
    assert!(
        summary.attempts_reaped >= 8,
        "all 8 attempts on expired connection must be reaped"
    );
    for fleet in &fleet_ids {
        assert!(
            summary.fleets.contains(fleet),
            "reaped fleet {fleet} must be returned for wake broadcast"
        );
    }

    let (expired_billed, released_threads): (i64, i64) = sqlx::query_as(
        "SELECT \
           (SELECT count(*) FROM exec.attempts \
             WHERE id = ANY($1) AND status = $2 AND settled_at IS NOT NULL AND billed_at IS NOT NULL), \
           (SELECT count(*) FROM exec.lanes \
             WHERE id = ANY($3) AND active_conn_id IS NULL AND run_expires_at < clock_timestamp())",
    )
    .bind(&attempt_ids)
    .bind(afd_state::sql::RUN_STATUS_EXPIRED)
    .bind(&fleet_ids)
    .fetch_one(&mut *fixture.db.acquire().await.expect("pooled conn"))
    .await
    .expect("verify expired attempts and released threads");
    assert_eq!(
        expired_billed, 8,
        "all 8 attempts must expire with billed_at stamped"
    );
    assert_eq!(
        released_threads, 8,
        "all 8 threads must release for immediate reassignment"
    );

    let closed_at: Option<Timestamp> = sqlx::query_scalar::<_, Option<jiff_sqlx::Timestamp>>(
        "SELECT closed_at FROM runner.connections WHERE id = $1",
    )
    .bind(&conn_id)
    .fetch_one(&mut *fixture.db.acquire().await.expect("pooled conn"))
    .await
    .expect("read connection closed_at")
    .map(jiff_sqlx::Timestamp::to_jiff);
    assert!(
        closed_at.is_some(),
        "expired connection row must be stamped closed_at"
    );

    let after_reaps = metrics.sum(
        "agentsfleet_connection_reaps_total",
        &[("outcome", "expired"), ("attempts_bucket", "2_8")],
    );
    assert!(
        after_reaps > before_reaps,
        "agentsfleet_connection_reaps_total must increment (before={before_reaps}, after={after_reaps})"
    );

    // Clean restart (empty connection_id) opens a new connection and supersedes active attempts.
    let Decision::Allowed(fresh_prep) = fixture
        .runners
        .prepare_connection(
            &fixture.runner_id,
            fixture.digest.clone(),
            None,
            None,
            clock::now(),
        )
        .await
        .expect("prepare fresh restart")
    else {
        panic!("expected fresh restart allowed");
    };
    assert!(!fresh_prep.is_reused());
    let Decision::Allowed(fresh_conn) = fixture
        .runners
        .confirm_lease(fresh_prep, 4)
        .await
        .expect("confirm fresh restart")
    else {
        panic!("expected fresh restart confirmed");
    };
    let superseded_attempts = fixture
        .seed_attempts(fresh_conn.authority.connection(), 2, 5)
        .await;
    let Decision::Allowed(restart_prep) = fixture
        .runners
        .prepare_connection(
            &fixture.runner_id,
            fixture.digest.clone(),
            None,
            None,
            clock::now(),
        )
        .await
        .expect("prepare second clean restart")
    else {
        panic!("expected second clean restart allowed");
    };
    let Decision::Allowed(restarted) = fixture
        .runners
        .confirm_lease(restart_prep, 4)
        .await
        .expect("confirm second clean restart")
    else {
        panic!("expected second clean restart confirmed");
    };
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

    fixture.cleanup().await;
}
