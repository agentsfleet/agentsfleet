//! Fail-closed `unfinished_tasks` loading proofs on judged chat runs.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_wire::memory::{MemoryDelta, Visibility};
use af_wire::turn::TurnKind;
use afd_admin::test_util::DecisionModelFixture;
use afd_db::config::DbRole;
use afd_db::test_util::mint_id;

use super::super::chat::{ASKED_LATER, Chat, FIRST_ANSWER, FIRST_MESSAGE, FOLLOW_UP, Issued};
use super::super::decision;
use super::with_fleet_run;
use crate::report_seed::SLICE;
use crate::support::Fixtures;

async fn insert_task_item_and_thread(
    tx: &mut sqlx::PgConnection,
    chat: &Chat,
    tenant: &Uuid7,
    task: &Uuid7,
    item: &Uuid7,
) {
    sqlx::query(
        "INSERT INTO fleet.task_items \
         (id, fleet_id, workspace_id, turn_id, binding_key, ordinal, binding_digest, action, \
          durable_task_id, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $1, 0, repeat('a', 64), 'new_work', $5, now(), now())",
    )
    .bind(item)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(mint_id())
    .bind(task)
    .execute(&mut *tx)
    .await
    .expect("seed task item");
    sqlx::query(
        "INSERT INTO loops.threads \
         (id, workspace_id, fleet_id, tenant_id, parent_thread_id, thread_type, status, \
          fencing_token, run_expires_at, created_at, updated_at) \
         VALUES ($1, $3, $2, $4, NULL, 'task', 'idle', 0, '-infinity'::timestamptz, now(), now()) \
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(task)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(tenant)
    .execute(&mut *tx)
    .await
    .expect("seed task thread");
}

async fn seed_judged_unfinished_task(chat: &Chat, title: &str) -> Uuid7 {
    let task = mint_id();
    let item = mint_id();
    let tenant = chat.fixtures.tenant_of(&chat.workspace).await;
    let mut conn = chat.fixtures.database.acquire().await.expect("seed conn");
    let mut tx = sqlx::Acquire::begin(&mut *conn).await.expect("seed tx");
    insert_task_item_and_thread(&mut tx, chat, &tenant, &task, &item).await;
    sqlx::query(
        "INSERT INTO fleet.tasks \
         (id, fleet_id, workspace_id, tenant_id, originating_task_item_id, title, \
          objective, questions, goal_hash, target, status, resource_version, generation, \
          stop_generation, input_sequence, covered_input_sequence, commit_sequence, \
          confirmed_commit_sequence, used_model_nanos, used_running_nanos, used_runs, \
          used_commits, used_decision_calls, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, 'objective', '[]'::jsonb, repeat('b', 64), \
          '{\"kind\":\"api_only\"}'::jsonb, 'running', 1, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, \
          now(), now())",
    )
    .bind(&task)
    .bind(&chat.fleet)
    .bind(&chat.workspace)
    .bind(&tenant)
    .bind(&item)
    .bind(title)
    .execute(&mut *tx)
    .await
    .expect("seed unfinished task");
    tx.commit().await.expect("commit seeded unfinished task");
    task
}

async fn enable_judged_chat_runner(chat: &Chat) -> DecisionModelFixture {
    let model = DecisionModelFixture::create(&chat.fixtures.database)
        .await
        .expect("decision model");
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

async fn seed_initial_memory_turn(chat: &Chat) {
    chat.ask(TurnKind::Chat, FIRST_MESSAGE, chat.fixtures.enrolled_at())
        .await;
    let first = chat.run(&chat.runner, chat.fixtures.enrolled_at()).await;
    chat.answer_remembering(
        &chat.runner,
        &first,
        FIRST_ANSWER,
        vec![MemoryDelta {
            key: Cow::Borrowed("mem-key"),
            content: Cow::Borrowed("mem-val"),
            category: Cow::Borrowed("core"),
            visibility: Visibility::Fleet,
        }],
        chat.fixtures.after(SLICE),
    )
    .await;
}

async fn verify_survives_memory_revoke(chat: &Chat, owner: &afd_db::Db, task_id: &Uuid7) {
    sqlx::query("REVOKE EXECUTE ON FUNCTION memory.window(uuid, uuid, boolean) FROM api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("revoke memory.window");

    chat.ask(TurnKind::Chat, FOLLOW_UP, chat.fixtures.after(ASKED_LATER))
        .await;
    let assigned = chat.assign(&chat.runner).await.expect("assign judged turn");
    assert!(assigned.opened.judged);
    let answer = chat
        .fixtures
        .plane()
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 2))
        .await
        .expect("judged issue survives broken memory.window")
        .expect("assigned");
    with_fleet_run(&answer, |run| {
        assert!(
            run.memory.is_none(),
            "broken memory.window degrades to None"
        );
        assert!(run.compaction.is_some(), "healthy compaction still loads");
        assert_eq!(run.unfinished_tasks.len(), 1);
        let task = run.unfinished_tasks.first().expect("unfinished task");
        assert_eq!(task.durable_task_id, task_id.as_str());
        assert_eq!(task.title, "still-running");
    });
    chat.answer(
        &chat.runner,
        &Issued::from_answer(&answer),
        "ok",
        chat.fixtures.after(SLICE * 3),
    )
    .await;
}

async fn verify_fails_closed_on_tasks_revoke(chat: &Chat, owner: &afd_db::Db) {
    sqlx::query("GRANT EXECUTE ON FUNCTION memory.window(uuid, uuid, boolean) TO api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("restore memory.window");
    chat.ask(
        TurnKind::Chat,
        "after-tasks-revoke",
        chat.fixtures.after(ASKED_LATER * 2),
    )
    .await;
    let assigned = chat
        .assign(&chat.runner)
        .await
        .expect("assign second judged turn");
    assert!(assigned.opened.judged);
    sqlx::query("REVOKE SELECT ON fleet.tasks FROM api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("revoke fleet.tasks");
    let err = chat
        .fixtures
        .plane()
        .assign_selected(assigned, &chat.runner, chat.fixtures.after(SLICE * 4))
        .await
        .expect_err("broken fleet.tasks MUST fail closed on judged chat run");
    assert_eq!(err.code(), af_core::error_code::INTERNAL_DB_QUERY);
    sqlx::query("GRANT SELECT ON fleet.tasks TO api_runtime")
        .execute(&mut *owner.acquire().await.expect("owner"))
        .await
        .expect("restore fleet.tasks");
}

/// Fault-injection proof for fail-closed unfinished-task loading on judged chat runs:
/// 1. Revoking `memory.window` falls back cleanly, degrades ONLY `memory` to `None`,
///    and STILL loads `unfinished_tasks`.
/// 2. Revoking `fleet.tasks` propagates `Err(INTERNAL_DB_QUERY)` (fail-closed)
///    instead of issuing a judged run with empty `unfinished_tasks`.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn test_assignment_context_unfinished_tasks_fail_closed_and_survive_memory_revoke() {
    let fixtures = Fixtures::create_isolated().await;
    let owner = fixtures.open(DbRole::Migrator).await;
    let chat = Chat::open_in(fixtures).await;
    let model = enable_judged_chat_runner(&chat).await;
    let task_id = seed_judged_unfinished_task(&chat, "still-running").await;

    seed_initial_memory_turn(&chat).await;
    verify_survives_memory_revoke(&chat, &owner, &task_id).await;
    verify_fails_closed_on_tasks_revoke(&chat, &owner).await;

    decision::select(&chat.fixtures, &chat.runner, None).await;
    model.finish().await.expect("cleanup decision model");
    owner.close().await;
    chat.fixtures.cleanup().await;
}
