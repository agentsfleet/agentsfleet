//! Polling, steer submission, and replacement-runner assertions for KVM
//! durable-task suites (`M265_001` §4 Dimensions 4.8 and 4.9).
#![cfg_attr(
    not(target_os = "linux"),
    expect(
        dead_code,
        reason = "KVM entry points run on Linux; helpers stay typechecked on every host"
    )
)]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::runner::NetworkPolicy;
use afd_state::sql::{RUN_STATUS_ACTIVE, RUN_STATUS_REPORTED};
use serde_json::{Value, json};
use tokio::sync::Notify;

use crate::e2e::Scenario;
use crate::e2e_seed::scenario_enrolment;
use crate::e2e_seed_keys::seed_tenant_key;
use crate::integration_tenant_registry::mint_tenant_token;

pub(super) const DEADLINE: Duration = Duration::from_secs(90);
pub(super) const POLL: Duration = Duration::from_millis(200);

pub(super) async fn wait_for_entered(live: &AtomicUsize, entered: &Notify, expected: usize) {
    tokio::time::timeout(DEADLINE, async {
        loop {
            let notified = entered.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if live.load(Ordering::SeqCst) >= expected {
                break;
            }
            notified.await;
        }
    })
    .await
    .expect("tasks enter the Firecracker runner");
}

pub(super) async fn wait_for_active_task_runs(scene: &Scenario, expected: i64) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    let mut matched = false;
    while tokio::time::Instant::now() < deadline {
        let mut conn = scene.booted.database.acquire().await.expect("connection");
        let count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM exec.attempts \
              WHERE fleet_id = $1 AND durable_task_id IS NOT NULL AND status = $2",
        )
        .bind(&scene.fleet)
        .bind(RUN_STATUS_ACTIVE)
        .fetch_one(&mut *conn)
        .await
        .expect("count active task runs");
        if count == expected {
            matched = true;
            break;
        }
        tokio::time::sleep(POLL).await;
    }
    assert!(matched, "timed out waiting for {expected} active task runs");
}

pub(super) async fn send_status_steer(scene: &Scenario) -> Uuid7 {
    let token = mint_tenant_token();
    seed_tenant_key(&scene.booted, &scene.tenant, &token, scene.seeded_at).await;
    let client = afd_identity::direct(Duration::from_secs(10))
        .build()
        .expect("tenant client");
    let url = format!(
        "{}/v1/workspaces/{}/fleets/{}/messages",
        scene.base, scene.workspace, scene.fleet
    );
    let response = client
        .post(url)
        .bearer_auth(&token)
        .json(&json!({"message": "report status", "operation_id": "kvm-status-check"}))
        .send()
        .await
        .expect("steer request answers");
    assert_eq!(response.status(), reqwest::StatusCode::ACCEPTED);
    let body: Value = response.json().await.expect("steer JSON");
    assert_eq!(
        body.get("disposition").and_then(Value::as_str),
        Some("started")
    );
    Uuid7::parse(
        body.get("turn_id")
            .and_then(Value::as_str)
            .expect("steer turn_id"),
    )
    .expect("valid steer turn_id")
}

pub(super) async fn wait_for_turn_processed(scene: &Scenario, turn_id: &Uuid7) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    let mut processed = false;
    while tokio::time::Instant::now() < deadline {
        if crate::reads::event_column(scene, turn_id, "status")
            .await
            .as_deref()
            == Some("processed")
        {
            processed = true;
            break;
        }
        tokio::time::sleep(POLL).await;
    }
    assert!(processed, "timed out waiting for turn {turn_id} to settle");
}

pub(super) async fn wait_for_reported_tasks(scene: &Scenario, tasks: &[Uuid7]) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    let mut all_done = false;
    while tokio::time::Instant::now() < deadline {
        let mut conn = scene.booted.database.acquire().await.expect("connection");
        let done: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM exec.attempts \
              WHERE durable_task_id = ANY($1::uuid[]) AND status = $2",
        )
        .bind(tasks)
        .bind(RUN_STATUS_REPORTED)
        .fetch_one(&mut *conn)
        .await
        .expect("count reported task runs");
        if usize::try_from(done).ok() == Some(tasks.len()) {
            all_done = true;
            break;
        }
        tokio::time::sleep(POLL).await;
    }
    assert!(all_done, "timed out waiting for task runs to report");
}

pub(super) async fn register_replacement_runner(scene: &Scenario) -> (Uuid7, String) {
    let mut request = scenario_enrolment(&scene.fleet);
    request.assigned_policy.durable_tasks_enabled = true;
    request.assigned_policy.network_policy = NetworkPolicy::AllowAll;
    request.assigned_policy.registry_allowlist.clear();
    request.assigned_policy.worker_count = 2;
    let enrolled = afd_runner::Runners::new(scene.booted.database.clone(), Entropy::new())
        .register(&request, "kvm-failover-replacement", af_core::clock::now())
        .await
        .expect("replacement runner registers");
    (enrolled.runner_id, enrolled.token.expose().to_owned())
}

pub(super) async fn wait_for_replacement_active(
    scene: &Scenario,
    durable_task_id: &Uuid7,
    replacement_id: &Uuid7,
) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    let mut active = false;
    while tokio::time::Instant::now() < deadline {
        let mut conn = scene.booted.database.acquire().await.expect("connection");
        let running: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM exec.attempts \
              WHERE durable_task_id = $1 AND runner_id = $2 AND status = $3)",
        )
        .bind(durable_task_id)
        .bind(replacement_id)
        .bind(RUN_STATUS_ACTIVE)
        .fetch_one(&mut *conn)
        .await
        .expect("check active replacement run");
        if running {
            active = true;
            break;
        }
        tokio::time::sleep(POLL).await;
    }
    assert!(active, "replacement runner did not claim failed-over task");
}

pub(super) async fn wait_for_replacement_report(
    scene: &Scenario,
    durable_task_id: &Uuid7,
    replacement_id: &Uuid7,
) {
    let deadline = tokio::time::Instant::now() + DEADLINE;
    let mut settled = false;
    while tokio::time::Instant::now() < deadline {
        let mut conn = scene.booted.database.acquire().await.expect("connection");
        let reported: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM exec.attempts \
              WHERE durable_task_id = $1 AND runner_id = $2 AND status = $3)",
        )
        .bind(durable_task_id)
        .bind(replacement_id)
        .bind(RUN_STATUS_REPORTED)
        .fetch_one(&mut *conn)
        .await
        .expect("check replacement run");
        if reported {
            settled = true;
            break;
        }
        tokio::time::sleep(POLL).await;
    }
    assert!(
        settled,
        "replacement runner did not settle failed-over task"
    );
}

pub(super) async fn thread_fence(scene: &Scenario, row_id: &Uuid7) -> i64 {
    let mut conn = scene.booted.database.acquire().await.expect("connection");
    sqlx::query_scalar("SELECT fencing_token FROM exec.lanes WHERE id = $1")
        .bind(row_id)
        .fetch_one(&mut *conn)
        .await
        .expect("read thread fence")
}
