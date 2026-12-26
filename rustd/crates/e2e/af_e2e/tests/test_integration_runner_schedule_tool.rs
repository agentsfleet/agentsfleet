//! A fleet's run arms and cancels its own schedule through the unified
//! `schedule` tool: the Rust runner's real loop, `guffbolt`'s `schedule` built
//! over the run's timer verbs, against the daemon's `/timers` route and live
//! PostgreSQL `loops.timers`.
//!
//! Named `test_integration_*` like the rest of the live-service suite. The runner
//! builds its sandboxes in Firecracker microVMs, so it runs on a KVM host: the
//! CI kernel job (`make test-integration-kvm`).
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test target: a step indexes the transcript it just read"
)]

use agentsfleetd::supervisor::Supervisor;
use serde_json::json;

use crate::definition_run::{offered_catalog, run_event};
use crate::e2e::scenario;
use crate::fake_model::{FakeModel, call, say};
use crate::https::Upstream;
use crate::schedules::{KOLKATA, WEEKLY};
use crate::test_integration_rust_runner::allow_all_egress;

/// What the model answers once its call came back.
const ANSWER: &str = "Scheduled the weekly check.";

/// The model's unified `schedule` call, firing on `cron`.
fn adding(cron: &str) -> Vec<guffbolt::Chunk> {
    vec![call(
        "add-1",
        "schedule",
        json!({
            "cron_expression": cron,
            "timezone": KOLKATA,
            "prompt": "weekly check",
        }),
    )]
}

async fn timers_held(scene: &crate::e2e::Scenario) -> i64 {
    let mut conn = scene.booted.database.acquire().await.expect("db conn");
    sqlx::query_scalar(
        "SELECT count(*) FROM loops.timers \
          WHERE fleet_id = $1 AND cancelled_at IS NULL AND fired_at IS NULL",
    )
    .bind(&scene.fleet)
    .fetch_one(&mut *conn)
    .await
    .expect("timer count query succeeds")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_fleet_runs_schedule_tool_creates_its_timer() {
    let mut supervisor = Supervisor::new();
    let scene = scenario(&mut supervisor).await;
    allow_all_egress(&scene).await;
    let upstream = Upstream::serve(Vec::new()).await;
    let (model, transcript) = FakeModel::new(vec![adding(WEEKLY), vec![say(ANSWER)]]);

    let settled = run_event(&scene, &scene.turn_id, &upstream, model).await;

    assert_eq!(
        (settled.status.as_str(), settled.answer.as_str()),
        ("processed", ANSWER)
    );
    let asked = transcript.asked();
    let mut offered = asked[0].tools.clone();
    offered.sort_unstable();
    assert_eq!(
        offered,
        offered_catalog(settled.browser_installed),
        "the fleet receives its full tool offer"
    );
    let result = &asked[1].results[0];
    assert!(result.contains("timer_id"), "{result}");
    assert_eq!(timers_held(&scene).await, 1);
    supervisor.shutdown().await;
    scene.cleanup().await;
}

/// The daemon refuses a schedule it would not run; the model reads its code,
/// and nothing is kept.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_schedule_the_daemon_refuses_reaches_the_model_and_keeps_nothing() {
    let mut supervisor = Supervisor::new();
    let scene = scenario(&mut supervisor).await;
    allow_all_egress(&scene).await;
    let upstream = Upstream::serve(Vec::new()).await;
    let (model, transcript) = FakeModel::new(vec![adding("61 * * * *"), vec![say(ANSWER)]]);

    let settled = run_event(&scene, &scene.turn_id, &upstream, model).await;

    assert_eq!(settled.status, "processed");
    let result = &transcript.asked()[1].results[0];
    assert!(result.starts_with("[agentsfleetd_refused] UZ-"), "{result}");
    assert_eq!(timers_held(&scene).await, 0);
    supervisor.shutdown().await;
    scene.cleanup().await;
}
