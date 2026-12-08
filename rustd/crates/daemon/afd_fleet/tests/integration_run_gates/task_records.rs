//! A chat run receives each unfinished task's full status record — title,
//! state, generation, pull request, last commit, checks, and last finished
//! run's answer — and history turns carry the task's id and title.

use af_core::{id::Uuid7, turn::status};
use af_wire::{
    durable_task::{
        DurableTaskCandidatePullRequest, DurableTaskCheck, DurableTaskInputCandidate,
        DurableTaskState,
    },
    run::TaggedRun,
};
use afd_admin::test_util::DecisionModelFixture;
use afd_db::test_util::mint_id;
use serde_json::json;

use super::{
    assign, bind, decision, drive, read_bound, ready_with_request, seed::seed_provider_resolution,
};
use crate::support::Fixtures;

const HEAD: &str = "1111111111111111111111111111111111111111";
const COMMIT: &str = "2222222222222222222222222222222222222222";
const TREE: &str = "3333333333333333333333333333333333333333";

struct SeededTask<'a> {
    fleet: &'a Uuid7,
    workspace: &'a Uuid7,
    tenant: &'a Uuid7,
    title: &'a str,
    state: &'a str,
    target: serde_json::Value,
    checks: Option<serde_json::Value>,
    answer: &'a str,
    commit: Option<&'a str>,
}

async fn seed_task_lane(tx: &mut sqlx::PgConnection, task: &Uuid7, spec: &SeededTask<'_>) {
    sqlx::query(
        "INSERT INTO exec.lanes \
         (id, workspace_id, fleet_id, tenant_id, parent_lane_id, lane_type, status, \
          fencing_token, run_expires_at, created_at, updated_at) \
         VALUES ($1, $3, $2, $4, $2, 'task', 'idle', 0, '-infinity'::timestamptz, now(), now()) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(task)
    .bind(spec.fleet)
    .bind(spec.workspace)
    .bind(spec.tenant)
    .execute(tx)
    .await
    .expect("durable task lane");
}

async fn seed_task(fixtures: &Fixtures, spec: &SeededTask<'_>) -> Uuid7 {
    let task = mint_id();
    let item = mint_id();
    let origin_turn = mint_id();
    let run_turn = mint_id();
    let mut conn = fixtures.database.acquire().await.expect("seed connection");
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.expect("seed tx");
    sqlx::query(
        "INSERT INTO fleet.durable_task_items \
         (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, action, \
          durable_task_id, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $1, 0, repeat('a', 64), 'new_work', $5, now(), now())",
    )
    .bind(&item)
    .bind(spec.fleet)
    .bind(spec.workspace)
    .bind(&origin_turn)
    .bind(&task)
    .execute(&mut *tx)
    .await
    .expect("task item");
    seed_task_lane(&mut tx, &task, spec).await;
    sqlx::query(
        "INSERT INTO fleet.durable_tasks \
         (id, fleet_id, workspace_id, tenant_id, originating_durable_task_item_id, title, \
          objective, questions, goal_digest, target, status, resource_version, generation, \
          stop_generation, input_sequence, covered_input_sequence, effect_cursor, \
          confirmed_effect_watermark, max_model_nanos, used_model_nanos, max_running_nanos, \
          used_running_nanos, max_runs, used_runs, max_publications, used_publications, \
          max_decision_calls, used_decision_calls, expires_at, created_at, updated_at, \
          wait_sequence, wait_expected_head, wait_checks, wait_updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, 'objective', '[]'::jsonb, repeat('b', 64), $7, $8, \
          1, 2, 0, 0, 0, 1, 1, 1000000000, 0, 1000000000, 0, 10, 1, 10, 1, 10, 1, \
          now() + interval '1 hour', now(), now(), \
          CASE WHEN $9::jsonb IS NULL THEN NULL ELSE 1 END, \
          CASE WHEN $9::jsonb IS NULL THEN NULL ELSE $10 END, \
          $9::jsonb, \
          CASE WHEN $9::jsonb IS NULL THEN NULL ELSE now() END)",
    )
    .bind(&task)
    .bind(spec.fleet)
    .bind(spec.workspace)
    .bind(spec.tenant)
    .bind(&item)
    .bind(spec.title)
    .bind(&spec.target)
    .bind(spec.state)
    .bind(&spec.checks)
    .bind(COMMIT)
    .execute(&mut *tx)
    .await
    .expect("durable task");
    if let Some(commit) = spec.commit {
        sqlx::query(
            "INSERT INTO fleet.durable_task_effects \
             (id, durable_task_id, fleet_id, workspace_id, source_item_id, original_run_id, \
              original_runner_id, original_fence, durable_task_generation, stop_generation, \
              ordinal, operation_id, covered_input_sequence, expected_head, tested_tree, \
              request_digest, issuance_expires_at, github_repository_id, github_installation_id, \
              status, commit_oid, target, created_at, updated_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7, 1, 2, 0, 1, $8, 0, $9, $10, repeat('c', 64), \
              now(), 41, 42, 'confirmed', $11, $12, now(), now())",
        )
        .bind(mint_id())
        .bind(&task)
        .bind(spec.fleet)
        .bind(spec.workspace)
        .bind(&item)
        .bind(mint_id())
        .bind(mint_id())
        .bind(mint_id())
        .bind(HEAD)
        .bind(TREE)
        .bind(commit)
        .bind(&spec.target)
        .execute(&mut *tx)
        .await
        .expect("confirmed publication");
    }
    sqlx::query(
        "INSERT INTO exec.messages \
         (id, lane_id, fleet_id, workspace_id, durable_task_id, actor, kind, status, request_json, \
          answer_text, opened_at, settled_at, created_at) \
         VALUES ($1, $4, $2, $3, $4, $5, 'continuation', $6, '{\"message\":\"continue\"}'::jsonb, \
          $7, now(), now(), now())",
    )
    .bind(&run_turn)
    .bind(spec.fleet)
    .bind(spec.workspace)
    .bind(&task)
    .bind(format!("durable_task:{task}"))
    .bind(status::PROCESSED)
    .bind(spec.answer)
    .execute(&mut *tx)
    .await
    .expect("finished task turn");
    tx.commit().await.expect("seed commit");
    task
}

async fn beat_task_capable(fixtures: &Fixtures, runner: &Uuid7) {
    fixtures
        .runners()
        .heartbeat(
            runner,
            &af_wire::runner::HeartbeatRequest {
                capability_report: Some(af_wire::runner::CapabilityReport {
                    durable_tasks_v1: true,
                    build_id: None,
                    engine: af_wire::runner::SandboxEngine::Firecracker,
                    isolation: af_wire::runner::Isolation::HardwareVm,
                    kvm: af_wire::runner::Kvm::Usable,
                    sandboxes_max: None,
                }),
                ..afd_runner::NO_REPORT
            },
            None,
            af_core::clock::now(),
        )
        .await
        .expect("task-capable heartbeat");
}

fn assert_records(records: &[DurableTaskInputCandidate], pr_task: &Uuid7, api_task: &Uuid7) {
    assert_eq!(records.len(), 2);
    let pr = records
        .iter()
        .find(|t| t.durable_task_id == pr_task.as_str())
        .expect("pr task record");
    assert_eq!(pr.title, "lint-fixer");
    assert_eq!(pr.state, DurableTaskState::Blocked);
    assert_eq!(pr.generation, 2);
    assert_eq!(
        pr.pull_request,
        Some(DurableTaskCandidatePullRequest {
            repository: "acme/shop".to_owned(),
            number: 88,
            url: "https://github.com/acme/shop/pull/88".to_owned(),
        })
    );
    assert_eq!(pr.last_commit.as_deref(), Some(COMMIT));
    assert_eq!(
        pr.checks,
        vec![DurableTaskCheck {
            id: 9,
            name: "ci/lint".to_owned(),
            app: "github-actions".to_owned(),
            status: "completed".to_owned(),
            conclusion: Some("failure".to_owned()),
        }]
    );
    assert_eq!(
        pr.last_answer.as_deref(),
        Some("Pushed lint fixes; ci/lint failed on src/api.ts.")
    );

    let api = records
        .iter()
        .find(|t| t.durable_task_id == api_task.as_str())
        .expect("api task record");
    assert_eq!(api.title, "triage-worker");
    assert_eq!(api.state, DurableTaskState::Running);
    assert_eq!(api.pull_request, None);
    assert_eq!(api.last_commit, None);
    assert_eq!(api.checks, []);
    assert_eq!(api.last_answer.as_deref(), Some("Checked 4 open alerts."));
}

// Dimension 7.2 — a chat run is handed every unfinished task's full record
// (PR number, confirmed commit, failing check conclusion, and last answer),
// and history turns carry `durable_task_id` and `durable_task_title`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_a_chat_run_is_handed_each_tasks_record() {
    let fixtures = Fixtures::create().await;
    let model = DecisionModelFixture::create(&fixtures.database)
        .await
        .expect("reviewed decision model fixture");
    let case = ready_with_request(&fixtures, r#"{"message":"report status"}"#).await;
    let workspace = super::seed::workspace_of(&fixtures, &case.fleet).await;
    decision::select(&fixtures, &case.runner, Some(&model.model.id)).await;
    beat_task_capable(&fixtures, &case.runner).await;
    bind(&fixtures, &case.fleet, read_bound()).await;
    fixtures
        .seed_wallet(&case.tenant, crate::report_seed::DEEP_POOL)
        .await;
    let _default = seed_provider_resolution(&fixtures, &case.fleet).await;

    let pr_target = json!({
        "kind": "existing_pr", "repository": "acme/shop", "repository_id": 41,
        "installation_id": 42, "number": 88, "branch": "fix-lint", "base": "main",
        "head": COMMIT, "tree": TREE, "url": "https://github.com/acme/shop/pull/88"
    });
    let checks = json!([{
        "id": 9, "name": "ci/lint", "app": "github-actions",
        "status": "completed", "conclusion": "failure"
    }]);
    let pr_task = seed_task(
        &fixtures,
        &SeededTask {
            fleet: &case.fleet,
            workspace: &workspace,
            tenant: &case.tenant,
            title: "lint-fixer",
            state: "blocked",
            target: pr_target,
            checks: Some(checks),
            answer: "Pushed lint fixes; ci/lint failed on src/api.ts.",
            commit: Some(COMMIT),
        },
    )
    .await;
    let api_task = seed_task(
        &fixtures,
        &SeededTask {
            fleet: &case.fleet,
            workspace: &workspace,
            tenant: &case.tenant,
            title: "triage-worker",
            state: "running",
            target: json!({"kind": "api_only"}),
            checks: None,
            answer: "Checked 4 open alerts.",
            commit: None,
        },
    )
    .await;

    let acquired = assign(&fixtures, &case).await;
    let body = drive(&fixtures, &case, acquired)
        .await
        .expect("chat run issued")
        .to_string();
    let TaggedRun::Fleet(payload) =
        serde_json::from_str::<TaggedRun<'_>>(&body).expect("typed run payload");
    assert_records(&payload.unfinished_tasks, &pr_task, &api_task);

    let history = afd_turns::view::History::new(fixtures.database.clone());
    let thread_rows = history
        .thread_page(&workspace, &case.fleet, None, 10)
        .await
        .expect("thread history");
    let pr_turn = thread_rows
        .iter()
        .find(|entry| entry.row.durable_task_id.as_ref() == Some(&pr_task))
        .expect("pr task turn in history");
    assert_eq!(
        pr_turn.row.durable_task_title.as_deref(),
        Some("lint-fixer")
    );

    decision::select(&fixtures, &case.runner, None).await;
    model.finish().await.expect("cleanup decision model");
    fixtures.cleanup().await;
}
