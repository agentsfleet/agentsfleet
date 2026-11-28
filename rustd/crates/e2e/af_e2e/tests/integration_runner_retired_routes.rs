//! The runner routes the stream replaced, against the daemon that ships.
//!
//! The runner reads the daemon's replies leniently, so a daemon that grows a
//! field never strands a runner built before it. The other direction stays
//! closed: what a runner WRITES is refused when it names a key the daemon does
//! not carry, because a runner believing something about the protocol that is
//! not true must find out at the first request, not in production.
//!
//! Marked `#[ignore]` like the rest of the live-service suite; run by
//! `make test-integration-rustd`. No test here starts a runner.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use agentsfleetd::supervisor::Supervisor;

use crate::e2e::scenario;
use crate::tail::run;
use crate::wire::report_body;

/// A key no build of the daemon carries.
const FUTURE: &str = "future";

/// A report naming an unknown key is refused, and the run survives to take
/// the correct one.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs live Postgres and NATS: make test-integration-rustd"]
async fn test_a_retired_report_route_cannot_settle_a_run() {
    let mut supervisor = Supervisor::new();
    let scene = scenario(&mut supervisor).await;
    #[expect(
        clippy::disallowed_methods,
        reason = "a plain client calls the daemon this test booted; a proxy rule and a deadline are not what the test proves"
    )]
    let http = reqwest::Client::new();
    let (run_id, fence) = run(&scene).await;
    let mut body = report_body(&run_id, &scene.turn_id, fence);
    let report = body.as_object_mut().expect("a report is a JSON object");
    report.insert(FUTURE.to_owned(), serde_json::Value::from(1));

    let refused = crate::wire::post(&http, &scene, "/v1/runners/me/reports", &body).await;
    assert_eq!(
        refused.status().as_u16(),
        404,
        "the retired report endpoint is absent"
    );

    body.as_object_mut()
        .expect("a report is a JSON object")
        .remove(FUTURE);
    let accepted = crate::wire::report(&scene, &body).await;
    assert!(accepted.is_ok(), "native report refused: {accepted:?}");

    supervisor.shutdown().await;
    scene.cleanup().await;
}

/// Every pull route the stream replaced answers 404 to an enrolled runner,
/// even for a live run, while the runner's own row still answers.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "needs live Postgres and NATS: make test-integration-rustd"]
async fn the_retired_runner_routes_answer_404() {
    let mut supervisor = Supervisor::new();
    let scene = scenario(&mut supervisor).await;
    #[expect(
        clippy::disallowed_methods,
        reason = "a plain client calls the daemon this test booted; a proxy rule and a deadline are not what the test proves"
    )]
    let http = reqwest::Client::new();
    let (run_id, _) = run(&scene).await;
    let retired = [
        "/v1/runners/me/heartbeats".to_owned(),
        "/v1/runners/me/runs".to_owned(),
        format!("/v1/runners/me/runs/{run_id}/renew"),
        format!("/v1/runners/me/runs/{run_id}/activity"),
        format!("/v1/runners/me/runs/{run_id}/folds"),
        "/v1/runners/me/reports".to_owned(),
    ];
    for path in &retired {
        let answer = crate::wire::post(&http, &scene, path, &serde_json::json!({})).await;
        assert_eq!(answer.status().as_u16(), 404, "POST {path} is retired");
    }
    let own = crate::wire::get(&http, &scene, "/v1/runners/me").await;
    assert_eq!(
        own.status().as_u16(),
        200,
        "the runner still reads its own row"
    );

    supervisor.shutdown().await;
    scene.cleanup().await;
}
