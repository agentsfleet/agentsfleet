//! Steer, input-receipt, and stale-continuation fixture helpers for `approval_and_settle_races`.

use af_core::id::Uuid7;
use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskBindingItem, DurableTaskBindingsInput,
    DurableTaskInputMode, DurableTaskInputReceiptInput,
};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use afd_turns::Producer;
use sqlx::pool::PoolConnection;

use super::super::{fixture::Case, task_tools::valid};

pub(super) async fn set_task_status_at_generation(
    case: &Case,
    task_id: &Uuid7,
    status: af_wire::durable_task::DurableTaskState,
    generation: i64,
) {
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query("UPDATE fleet.tasks SET status = $2, generation = $3 WHERE id = $1")
        .bind(task_id)
        .bind(status.as_str())
        .bind(generation)
        .execute(&mut *db)
        .await
        .expect("advance task status and generation");
    sqlx::query(
        "UPDATE loops.threads SET active_run_id = NULL, active_connection_id = NULL, \
         run_expires_at = now() - interval '1 second', ready_at = NULL WHERE id = $1",
    )
    .bind(task_id)
    .execute(&mut *db)
    .await
    .expect("clear task lane");
}

pub(super) fn steer_input(
    case: &Case,
    task_id: &Uuid7,
    source: &Uuid7,
) -> garde::Valid<DurableTaskBindingsInput> {
    valid(DurableTaskBindingsInput {
        fencing_token: case.run().fencing_token,
        source_turn_id: source.to_string(),
        operation_id: mint_id().to_string(),
        items: vec![DurableTaskBindingItem::Steer {
            durable_task_id: task_id.to_string(),
            text: "focus on failing auth test".to_owned(),
        }],
    })
}

pub(super) async fn seed_steered_chat_item(case: &Case, task_id: &Uuid7, source: &Uuid7) -> Uuid7 {
    let input = steer_input(case, task_id, source);
    let out = case
        .tasks
        .interpret(case.run(), &input)
        .await
        .expect("steer task from chat");
    let item_id = &out.items.first().expect("steered item").item_id;
    Uuid7::parse(item_id).expect("item uuid")
}

pub(super) async fn bind_task_run_with_idle_chat_lane(case: &Case, task_id: &Uuid7) {
    case.attach(task_id).await;
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    let task_turn: Uuid7 =
        sqlx::query_scalar("SELECT id FROM loops.active_turns WHERE durable_task_id = $1 LIMIT 1")
            .bind(task_id)
            .fetch_one(&mut *db)
            .await
            .expect("task continuation turn");
    sqlx::query("UPDATE loops.runs SET turn_id = $2 WHERE id = $1")
        .bind(&case.held.run_key)
        .bind(&task_turn)
        .execute(&mut *db)
        .await
        .expect("run bound to task turn");
    sqlx::query(
        "UPDATE loops.threads SET active_run_id = NULL, active_connection_id = NULL, \
         run_expires_at = now() - interval '1 second' WHERE id = $1",
    )
    .bind(&case.scope.fleet_id)
    .execute(&mut *db)
    .await
    .expect("idle chat lane");
}

pub(super) fn answered_receipt_input(
    case: &Case,
    task_id: &Uuid7,
    source: &Uuid7,
    item_id: &Uuid7,
) -> garde::Valid<DurableTaskInputReceiptInput> {
    garde::Unvalidated::new(DurableTaskInputReceiptInput {
        fencing_token: case.run().fencing_token,
        source_turn_id: source.to_string(),
        item_id: item_id.to_string(),
        operation_id: mint_id().to_string(),
        durable_task: Some(DecisionDurableTaskVersion {
            durable_task_id: task_id.to_string(),
            generation: 1,
        }),
        mode: DurableTaskInputMode::Answered,
        response_text: Some("Incorporated steer into the task.".to_owned()),
    })
    .validate()
    .expect("valid input receipt")
}

pub(super) async fn assert_thread_unlocked_nowait(
    conn: &mut PoolConnection<sqlx::Postgres>,
    thread_id: &Uuid7,
) {
    let locked: Uuid7 =
        sqlx::query_scalar("SELECT id FROM loops.threads WHERE id = $1 FOR NO KEY UPDATE NOWAIT")
            .bind(thread_id)
            .fetch_one(&mut **conn)
            .await
            .expect("task thread must still be unlocked while blocked on chat thread");
    assert_eq!(&locked, thread_id);
}

pub(super) async fn seed_queued_question_answer(
    case: &Case,
    task_id: &Uuid7,
    generation: i64,
    resumes_turn_id: &Uuid7,
) -> Uuid7 {
    let id = mint_id();
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query(
        "INSERT INTO loops.active_turns \
           (id, thread_id, fleet_id, workspace_id, producer, producer_key, payload_digest, \
            actor, kind, status, request_json, resumes_turn_id, \
            durable_task_id, durable_task_generation, created_at, updated_at) \
         VALUES ($1, $2, $3, $4, $5, $6, repeat('b', 64), 'continuation:seed', \
            $9, $10, '{}'::jsonb, $7, $2, $8, now(), now())",
    )
    .bind(&id)
    .bind(task_id)
    .bind(&case.scope.fleet_id)
    .bind(&case.scope.workspace_id)
    .bind(Producer::QuestionAnswer.as_str())
    .bind(id.as_str())
    .bind(resumes_turn_id)
    .bind(generation)
    .bind(af_wire::turn::TurnKind::Continuation.as_str())
    .bind(af_core::turn::status::QUEUED)
    .execute(&mut *db)
    .await
    .expect("seed queued question answer");
    id
}
