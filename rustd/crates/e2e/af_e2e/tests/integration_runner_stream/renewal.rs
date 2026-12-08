//! Renewal outcomes and folds preserve their complete native answers and durable fences.
#![expect(clippy::expect_used, reason = "integration preconditions fail loudly")]

use af_stream::Transport;
use af_wire::protocol::StreamKind;
use agentsfleetd::supervisor::Supervisor;
use serde_json::json;

use super::raw::Native;
use crate::{e2e::scenario, wire};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn native_renewal_keeps_usage_acknowledgements_and_independent_refusals() {
    for transport in [Transport::H2, Transport::H3] {
        let mut supervisor = Supervisor::new();
        let scene = scenario(&mut supervisor).await;
        let mut native = Native::connect(&scene, transport).await;
        native.heartbeat().await;
        native.ready().await;
        let assignment = native.expect(StreamKind::Work, "run").await;
        let (run, fence) =
            wire::run_and_fence(assignment.pointer("/run").expect("native response field"));
        let report = wire::report_body(&run, &scene.turn_id, fence);
        mixed_usage_and_lease(&mut native, &run, fence, &report).await;
        empty_folds(&mut native, &run, fence).await;
        cancellation(&scene, &mut native, &run, fence).await;
        final_report(&scene, &mut native, &report).await;
        native.close().await;
        supervisor.shutdown().await;
        scene.cleanup().await;
    }
}

async fn mixed_usage_and_lease(
    native: &mut Native,
    run: &str,
    fence: u64,
    report: &serde_json::Value,
) {
    let missing = afd_db::test_util::mint_id();
    native
        .send(
            StreamKind::Control,
            &json!({
                "type":"usage_report",
                "request_id":4,
                "attempt_id":run,
                "fencing_token":fence,
                "seq":1,
                "lines":(*wire::pointer(report, "/requests"))
            }),
        )
        .await;
    let ack = native.expect(StreamKind::Control, "usage_ack").await;
    assert_eq!((*wire::pointer(&ack, "/attempt_id")), run);
    assert_eq!((*wire::pointer(&ack, "/answer/status")), "ok");
    assert_eq!(
        (*wire::pointer(&ack, "/answer/response/recorded_through")),
        1
    );

    native
        .send(
            StreamKind::Control,
            &json!({
                "type":"usage_report",
                "request_id":41,
                "attempt_id":missing,
                "fencing_token":fence,
                "seq":0,
                "lines":[]
            }),
        )
        .await;
    let refused = native.expect(StreamKind::Control, "usage_ack").await;
    assert_eq!((*wire::pointer(&refused, "/attempt_id")), missing.as_str());
    assert_eq!((*wire::pointer(&refused, "/answer/status")), "refused");
    assert_eq!(
        (*wire::pointer(&refused, "/answer/error_code")),
        af_core::error_code::RUN_NOT_FOUND.as_str()
    );
    assert_eq!((*wire::pointer(&refused, "/answer/retryable")), false);

    native
        .send(
            StreamKind::Control,
            &json!({
                "type":"lease_heartbeat",
                "request_id":42,
                "connection_id":native.owner,
                "host_facts":wire::capable_beat(),
                "active_attempts":[run],
                "parked":[],
                "closing":false
            }),
        )
        .await;
    let lease_ack = native.expect(StreamKind::Control, "lease_ack").await;
    assert_eq!((*wire::pointer(&lease_ack, "/answer/status")), "ok");
    assert!((*wire::pointer(&lease_ack, "/answer/response/lease_expires_at")).is_string());
}

async fn empty_folds(native: &mut Native, run: &str, fence: u64) {
    native
        .send(
            StreamKind::Work,
            &json!({
                "type":"folds", "request_id":5, "run_id":run,
                "request":{"fencing_token":fence,"after_sequence":0}
            }),
        )
        .await;
    let folded = native.expect(StreamKind::Work, "folded").await;
    assert_eq!(
        (*wire::pointer(&folded, "/answer")),
        json!({"status":"ok", "response":{"inputs":[]}})
    );
}

async fn cancellation(scene: &crate::e2e::Scenario, native: &mut Native, run: &str, fence: u64) {
    sqlx::query("UPDATE exec.attempts SET cancel_requested_at=now() WHERE id=$1")
        .bind(af_core::id::Uuid7::parse(run).expect("issued UUIDv7"))
        .execute(
            &mut *scene
                .booted
                .database
                .acquire()
                .await
                .expect("cancellation connection"),
        )
        .await
        .expect("durable cancellation without a bus publish");
    native
        .send(
            StreamKind::Control,
            &json!({
                "type":"usage_report",
                "request_id":6,
                "attempt_id":run,
                "fencing_token":fence,
                "seq":0,
                "lines":[]
            }),
        )
        .await;
    let cancelled = native.expect(StreamKind::Control, "usage_ack").await;
    assert_eq!(
        (*wire::pointer(&cancelled, "/answer/error_code")),
        af_core::error_code::RUN_CANCELLED.as_str()
    );
    assert_eq!((*wire::pointer(&cancelled, "/answer/retryable")), false);
}

async fn final_report(
    scene: &crate::e2e::Scenario,
    native: &mut Native,
    report: &serde_json::Value,
) {
    native
        .send(
            StreamKind::Reports,
            &json!({"type":"report", "request_id":7, "request":report}),
        )
        .await;
    let settled = native.expect(StreamKind::Reports, "report_ack").await;
    assert_eq!((*wire::pointer(&settled, "/answer/status")), "ok");
    let lines: i64 =
        sqlx::query_scalar("SELECT count(*) FROM billing.usage_events WHERE turn_id=$1 AND seq=1")
            .bind(&scene.turn_id)
            .fetch_one(
                &mut *scene
                    .booted
                    .database
                    .acquire()
                    .await
                    .expect("usage observer"),
            )
            .await
            .expect("read usage after renewal and final report");
    assert_eq!(
        lines, 1,
        "the acknowledged provider request is not charged twice"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn mid_run_usage_exhaustion_pushes_immediate_cancel() {
    for transport in [Transport::H2, Transport::H3] {
        let mut supervisor = Supervisor::new();
        let scene = scenario(&mut supervisor).await;
        // Set a low-balance wallet so no tranche is leased and mid-run exhaustion triggers cleanly.
        sqlx::query("UPDATE billing.wallets SET balance_nanos = 50000000 WHERE tenant_id = $1")
            .bind(&scene.tenant)
            .execute(&mut *scene.booted.database.acquire().await.expect("wallet"))
            .await
            .expect("seed low balance");
        let mut native = Native::connect(&scene, transport).await;
        native.heartbeat().await;
        native.ready().await;
        let assignment = native.expect(StreamKind::Work, "run").await;
        let (run, fence) =
            wire::run_and_fence(assignment.pointer("/run").expect("native response field"));
        // Drain the wallet mid-run so the next Up::UsageReport hits RUN_RENEWAL_NO_CREDITS.
        sqlx::query("UPDATE billing.wallets SET balance_nanos = 0 WHERE tenant_id = $1")
            .bind(&scene.tenant)
            .execute(&mut *scene.booted.database.acquire().await.expect("wallet"))
            .await
            .expect("drain wallet");
        native
            .send(
                StreamKind::Control,
                &json!({
                    "type":"usage_report",
                    "request_id":9,
                    "attempt_id":run,
                    "fencing_token":fence,
                    "seq":0,
                    "lines":[]
                }),
            )
            .await;
        let ack = native.expect(StreamKind::Control, "usage_ack").await;
        assert_eq!(
            (*wire::pointer(&ack, "/answer/error_code")),
            af_core::error_code::RUN_RENEWAL_NO_CREDITS.as_str()
        );
        let cancel = native.expect(StreamKind::Control, "cancel").await;
        assert_eq!((*wire::pointer(&cancel, "/run_id")), run);
        assert_eq!(
            (*wire::pointer(&cancel, "/error_code")),
            af_core::error_code::RUN_RENEWAL_NO_CREDITS.as_str()
        );
        native.close().await;
        supervisor.shutdown().await;
        scene.cleanup().await;
    }
}
