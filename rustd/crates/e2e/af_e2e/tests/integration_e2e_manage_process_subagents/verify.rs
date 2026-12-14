//! Database, billing rollup, and CLI JSON assertions for the live
//! `manage_process` and async subagent orchestration suite.
#![expect(
    clippy::expect_used,
    clippy::panic,
    reason = "test target: end-to-end assertions fail loudly with diagnostics"
)]

use std::time::Duration;

use af_crypto::entropy::Entropy;
use af_wire::runner::{AssignedPolicy, NetworkPolicy, SandboxTier};
use serde_json::{Value, json};
use sqlx::Row as _;

use crate::e2e::Scenario;

use super::{FINAL_SUMMARY, ROLE_A, ROLE_B};

const DEADLINE: Duration = Duration::from_secs(45);
const POLL: Duration = Duration::from_millis(75);

pub(super) async fn wait_final_summary(scene: &Scenario) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    while tokio::time::Instant::now() < deadline {
        let mut conn = scene.booted.database.acquire().await.expect("db conn");
        let found: bool = sqlx::query_scalar(
            "SELECT EXISTS ( \
                SELECT 1 FROM loops.done_turns \
                 WHERE fleet_id = $1 AND status = 'processed' AND answer_text = $2 \
             )",
        )
        .bind(&scene.fleet)
        .bind(FINAL_SUMMARY)
        .fetch_one(&mut *conn)
        .await
        .expect("query final summary");
        if found {
            return;
        }
        tokio::time::sleep(POLL).await;
    }
    panic!("parent lane never produced final merged summary {FINAL_SUMMARY:?}");
}

pub(super) async fn assert_wallet_and_subagent_rollup(scene: &Scenario) {
    let mut conn = scene.booted.database.acquire().await.expect("db conn");
    let row = sqlx::query(
        "SELECT count(*)::bigint AS rows, count(DISTINCT a.thread_id)::bigint AS lanes, \
                COALESCE(SUM(u.charged_nanos), 0)::bigint AS total_cost \
           FROM billing.usage_events u \
           JOIN loops.runs a ON a.id = u.run_id \
          WHERE u.fleet_id = $1 AND u.tenant_id = $2",
    )
    .bind(&scene.fleet)
    .bind(&scene.tenant)
    .fetch_one(&mut *conn)
    .await
    .expect("query billing.usage_events");
    let rows: i64 = row.try_get("rows").expect("rows");
    let lanes: i64 = row.try_get("lanes").expect("lanes");
    let total_cost: i64 = row.try_get("total_cost").expect("total_cost");
    assert!(
        rows >= 3 && lanes >= 3,
        "expected parent + 2 child lanes billed, got rows={rows} lanes={lanes}"
    );
    assert!(
        total_cost > 0,
        "expected non-zero rolled-up wallet usage cost"
    );
}

pub(super) fn assert_cli_steer_events(steer: &Value) {
    assert_eq!(steer["status"], json!("processed"), "{steer}");
    let events = steer["events"]
        .as_array()
        .expect("steer JSON carries incremental SSE events");
    let kinds: Vec<&str> = events.iter().filter_map(|e| e["kind"].as_str()).collect();
    assert!(
        kinds.contains(&"process_started"),
        "missing process_started SSE: {kinds:?}"
    );
    assert!(
        kinds.contains(&"process_exited"),
        "missing process_exited SSE: {kinds:?}"
    );
    assert!(
        kinds.contains(&"subagent_spawned"),
        "missing subagent_spawned SSE: {kinds:?}"
    );
}

pub(super) fn assert_cli_logs(logs: &Value) {
    let subagents = logs["subagents"]
        .as_array()
        .expect("logs JSON carries subagents list");
    assert_eq!(
        subagents.len(),
        2,
        "expected two settled share subagents: {logs}"
    );
    for expected_role in [ROLE_A, ROLE_B] {
        assert!(
            subagents.iter().any(|s| {
                s["role"] == expected_role
                    && s["workspace_mode"] == "share"
                    && s["status"] == "idle"
            }),
            "missing settled idle share subagent {expected_role} in {logs}"
        );
    }
    let items = logs["items"].as_array().expect("logs JSON carries items");
    let subagent_turns = items
        .iter()
        .filter(|t| t["event_type"] == "subagent_msg" && t["status"] == "processed")
        .count();
    assert!(
        subagent_turns >= 4,
        "expected child + parent subagent_msg turns processed in CLI logs: {logs}"
    );
}

pub(super) async fn settle_initial_turn(scene: &Scenario) {
    let mut conn = scene.booted.database.acquire().await.expect("db conn");
    sqlx::query(
        "WITH moved AS (DELETE FROM loops.active_turns WHERE id = $1 RETURNING *) \
         INSERT INTO loops.done_turns \
           (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
            producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
            resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at, \
            settled_at, durable_task_id, durable_task_generation, durable_task_activity, \
            durable_task_activity_sequence, opening_counted, created_at) \
         SELECT id, sequence, thread_id, fleet_id, workspace_id, kind, actor, 'processed', \
                producer, producer_key, payload_digest, request_json, reply_provider, \
                reply_address, resumes_turn_id, run_fence, input_run_id, input_fence, \
                now(), interpreted_at, now(), durable_task_id, durable_task_generation, \
                durable_task_activity, durable_task_activity_sequence, (opened_at IS NOT NULL), \
                created_at FROM moved",
    )
    .bind(&scene.turn_id)
    .execute(&mut *conn)
    .await
    .expect("settle initial turn");
}

pub(super) async fn configure_runner(scene: &Scenario, workers: u32) {
    let policy = AssignedPolicy {
        durable_tasks_enabled: true,
        decision_model_id: None,
        sandbox_tier: SandboxTier::Firecracker,
        network_policy: NetworkPolicy::AllowAll,
        registry_allowlist: Vec::new(),
        worker_count: workers,
    };
    afd_runner::Runners::new(scene.booted.database.clone(), Entropy::new())
        .platform()
        .edit(
            &scene.runner_id,
            afd_runner::RunnerEdit {
                assigned_policy: Some(&policy),
                labels: None,
            },
            af_core::clock::now(),
        )
        .await
        .expect("configure runner worker_count");
}
