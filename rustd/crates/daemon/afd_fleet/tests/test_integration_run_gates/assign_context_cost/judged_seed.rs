//! Judged-runner and durable-task fixture seeders for assignment cost proofs.

use std::time::Duration;

use af_core::id::Uuid7;
use afd_admin::test_util::DecisionModelFixture;
use afd_db::test_util::mint_id;
use serde_json::json;

use super::super::chat::Chat;
use super::super::decision;

pub(super) const JUDGED_COMMIT: &str = "2222222222222222222222222222222222222222";

struct TaskFixture<'a> {
    title: &'a str,
    state: &'a str,
    target: serde_json::Value,
    checks: Option<serde_json::Value>,
    commit: Option<&'a str>,
    answer: Option<&'a str>,
    created_at: jiff::Timestamp,
    terminal_at: Option<jiff::Timestamp>,
}

async fn insert_task_commit(
    tx: &mut sqlx::PgConnection,
    chat: &Chat,
    task: &Uuid7,
    item: &Uuid7,
    created: jiff_sqlx::Timestamp,
    spec: &TaskFixture<'_>,
) {
    let Some(commit) = spec.commit else {
        return;
    };
    sqlx::query(
        "INSERT INTO fleet.task_commits \
         (id, durable_task_id, fleet_id, workspace_id, source_item_id, original_run_id, \
          original_runner_id, original_fence, durable_task_generation, stop_generation, \
          ordinal, operation_id, covered_input_sequence, expected_head, tested_tree, \
          request_digest, issuance_expires_at, github_repository_id, github_installation_id, \
          status, commit_oid, target, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, $7, 1, 2, 0, 1, $8, 0, repeat('1', 40), \
          repeat('3', 40), repeat('c', 64), $9, 41, 42, 'confirmed', $10, $11, $9, $9)",
    )
    .bind(mint_id())
    .bind(task)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(item)
    .bind(mint_id())
    .bind(mint_id())
    .bind(mint_id())
    .bind(created)
    .bind(commit)
    .bind(&spec.target)
    .execute(&mut *tx)
    .await
    .expect("seed task commit");
}

async fn insert_done_task_turn(
    tx: &mut sqlx::PgConnection,
    chat: &Chat,
    task: &Uuid7,
    created: jiff_sqlx::Timestamp,
    answer: Option<&str>,
) {
    let Some(answer) = answer else {
        return;
    };
    sqlx::query(
        "INSERT INTO loops.done_turns \
         (id, thread_id, fleet_id, workspace_id, durable_task_id, actor, kind, status, \
          request_json, answer_text, opened_at, settled_at, created_at) \
         VALUES ($1, $4, $2, $3, $4, $5, 'continuation', 'processed', \
          '{\"message\":\"continue\"}'::jsonb, $6, $7, $7, $7)",
    )
    .bind(mint_id())
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(task)
    .bind(format!("durable_task:{task}"))
    .bind(answer)
    .bind(created)
    .execute(&mut *tx)
    .await
    .expect("seed done task turn");
}

async fn insert_task_item_and_thread(
    tx: &mut sqlx::PgConnection,
    chat: &Chat,
    tenant: &Uuid7,
    task: &Uuid7,
    item: &Uuid7,
    created: jiff_sqlx::Timestamp,
) {
    sqlx::query(
        "INSERT INTO fleet.task_items \
         (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, action, \
          durable_task_id, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $1, 0, repeat('a', 64), 'new_work', $5, $6, $6)",
    )
    .bind(item)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(mint_id())
    .bind(task)
    .bind(created)
    .execute(&mut *tx)
    .await
    .expect("seed task item");
    sqlx::query(
        "INSERT INTO loops.threads \
         (id, workspace_id, fleet_id, tenant_id, parent_thread_id, thread_type, status, \
          fencing_token, run_expires_at, created_at, updated_at) \
         VALUES ($1, $3, $2, $4, NULL, 'task', 'idle', 0, '-infinity'::timestamptz, $5, $5) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(task)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(tenant)
    .bind(created)
    .execute(&mut *tx)
    .await
    .expect("seed task thread");
}

async fn seed_durable_task(chat: &Chat, spec: &TaskFixture<'_>) -> Uuid7 {
    let task = mint_id();
    let item = mint_id();
    let tenant = chat.fixtures.tenant_of(&chat.workspace).await;
    let created = jiff_sqlx::Timestamp::from(spec.created_at);
    let terminal = spec.terminal_at.map(jiff_sqlx::Timestamp::from);
    let mut conn = chat.fixtures.database.acquire().await.expect("seed conn");
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.expect("seed tx");
    insert_task_item_and_thread(&mut tx, chat, &tenant, &task, &item, created).await;
    sqlx::query(
        "INSERT INTO fleet.tasks \
         (id, fleet_id, workspace_id, tenant_id, originating_task_item_id, title, \
          objective, questions, goal_hash, target, status, resource_version, generation, \
          stop_generation, input_sequence, covered_input_sequence, commit_sequence, \
          confirmed_commit_sequence, used_model_nanos, used_running_nanos, used_runs, \
          used_commits, used_decision_calls, terminal_at, created_at, updated_at, \
          wait_head, wait_state) \
         VALUES ($1, $2, $3, $4, $5, $6, 'objective', '[]'::jsonb, repeat('b', 64), $7, $8, \
          1, 2, 0, 0, 0, 1, 1, 0, 0, 1, 1, 1, $9, $10, $10, \
          CASE WHEN $11::jsonb IS NULL THEN NULL ELSE $12 END, \
          CASE WHEN $11::jsonb IS NULL THEN NULL \
               ELSE jsonb_build_object('sequence', 1, 'checks', $11::jsonb, 'updated_at', $10) END)",
    )
    .bind(&task)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(&tenant)
    .bind(&item)
    .bind(spec.title)
    .bind(&spec.target)
    .bind(spec.state)
    .bind(terminal)
    .bind(created)
    .bind(&spec.checks)
    .bind(spec.commit)
    .execute(&mut *tx)
    .await
    .expect("seed task");
    insert_task_commit(&mut tx, chat, &task, &item, created, spec).await;
    insert_done_task_turn(&mut tx, chat, &task, created, spec.answer).await;
    tx.commit().await.expect("commit seeded task");
    task
}

pub(super) async fn enable_judged_runner(chat: &Chat) -> DecisionModelFixture {
    let model = DecisionModelFixture::create(&chat.fixtures.database)
        .await
        .expect("decision model fixture");
    decision::select(&chat.fixtures, &chat.runner, Some(&model.model.id)).await;
    chat.fixtures
        .runners()
        .heartbeat(
            &chat.runner,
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
    model
}

fn older_pr_task_fixture(chat: &Chat) -> TaskFixture<'static> {
    TaskFixture {
        title: "lint-fixer",
        state: "blocked",
        target: json!({
            "kind": "existing_pr", "repository": "acme/shop", "repository_id": 41,
            "installation_id": 42, "number": 88, "branch": "fix-lint", "base": "main",
            "head": JUDGED_COMMIT, "tree": "3".repeat(40),
            "url": "https://github.com/acme/shop/pull/88"
        }),
        checks: Some(json!([{
            "id": 9, "name": "ci/lint", "app": "github-actions",
            "status": "completed", "conclusion": "failure"
        }])),
        commit: Some(JUDGED_COMMIT),
        answer: Some("ci/lint failed"),
        created_at: chat.fixtures.after(Duration::from_secs(10)),
        terminal_at: None,
    }
}

pub(super) async fn seed_judged_tasks(chat: &Chat) -> (Uuid7, Uuid7) {
    let older_pr_task = seed_durable_task(chat, &older_pr_task_fixture(chat)).await;
    let newer_api_task = seed_durable_task(
        chat,
        &TaskFixture {
            title: "triage-worker",
            state: "running",
            target: json!({"kind": "api_only"}),
            checks: None,
            commit: None,
            answer: Some("Checked 4 open alerts."),
            created_at: chat.fixtures.after(Duration::from_secs(20)),
            terminal_at: None,
        },
    )
    .await;
    let _terminal_task = seed_durable_task(
        chat,
        &TaskFixture {
            title: "already-done",
            state: "done",
            target: json!({"kind": "api_only"}),
            checks: None,
            commit: None,
            answer: Some("Finished."),
            created_at: chat.fixtures.after(Duration::from_secs(30)),
            terminal_at: Some(chat.fixtures.after(Duration::from_secs(31))),
        },
    )
    .await;
    (older_pr_task, newer_api_task)
}
