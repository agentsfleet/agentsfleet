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

use super::super::{
    fixture::{Case, GOALS},
    task_tools::{statement, task_start, valid},
};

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

async fn insert_active_task_run(
    db: &mut sqlx::PgConnection,
    task_run_id: &Uuid7,
    task_id: &Uuid7,
    task_turn: &Uuid7,
    task_fence: i64,
    chat_run_id: &Uuid7,
) {
    let sql = "INSERT INTO loops.runs (id, workspace_id, tenant_id, fleet_id, thread_id, \
        turn_id, turn_created_at, posture, provider, model, last_metered_at, runner_id, \
        active_connection_id, fencing_token, status, durable_task_id, durable_task_generation, \
        durable_task_stop_generation, run_expires_at, created_at, updated_at) \
        SELECT $1, workspace_id, tenant_id, fleet_id, $2, $3, turn_created_at, posture, provider, \
        model, last_metered_at, runner_id, active_connection_id, $4, 'active', $2, 1, 0, \
        run_expires_at, now(), now() FROM loops.runs WHERE id = $5";
    sqlx::query(sql)
        .bind(task_run_id)
        .bind(task_id)
        .bind(task_turn)
        .bind(task_fence)
        .bind(chat_run_id)
        .execute(&mut *db)
        .await
        .expect("insert concurrent active task run");
}

pub(super) async fn seed_concurrent_active_task_run(case: &Case, task_id: &Uuid7) -> (Uuid7, i64) {
    let (task_run_id, task_fence) = (mint_id(), 99_i64);
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    let task_turn: Uuid7 =
        sqlx::query_scalar("SELECT id FROM loops.active_turns WHERE durable_task_id = $1 LIMIT 1")
            .bind(task_id)
            .fetch_one(&mut *db)
            .await
            .expect("task turn");
    insert_active_task_run(
        &mut db,
        &task_run_id,
        task_id,
        &task_turn,
        task_fence,
        &case.held.run_key,
    )
    .await;
    let upsert_thread = "INSERT INTO loops.threads (id, workspace_id, fleet_id, tenant_id, \
        thread_type, status, fencing_token, active_run_id, last_runner_id, active_connection_id, \
        run_expires_at, created_at, updated_at) \
        SELECT $1, workspace_id, fleet_id, tenant_id, 'durable_task', 'running', $4, $2, \
        runner_id, active_connection_id, now() + interval '5 minutes', now(), now() \
        FROM loops.runs WHERE id = $3 ON CONFLICT (id) DO UPDATE SET status = 'running', \
        fencing_token = EXCLUDED.fencing_token, active_run_id = EXCLUDED.active_run_id, \
        last_runner_id = EXCLUDED.last_runner_id, active_connection_id = EXCLUDED.active_connection_id, \
        run_expires_at = EXCLUDED.run_expires_at";
    sqlx::query(upsert_thread)
        .bind(task_id)
        .bind(&task_run_id)
        .bind(&case.held.run_key)
        .bind(task_fence)
        .execute(&mut *db)
        .await
        .expect("bind task lane to concurrent run");
    sqlx::query("UPDATE fleet.tasks SET status = 'running' WHERE id = $1")
        .bind(task_id)
        .execute(&mut *db)
        .await
        .expect("mark task running");
    (task_run_id, task_fence)
}

pub(super) async fn start_task_on_separate_turn(case: &Case) -> Uuid7 {
    let init_turn = case
        .source(
            Producer::Steer,
            &afd_turns::view::steer_actor("task_init_owner"),
        )
        .await;
    case.assign(&init_turn).await;
    let op = mint_id();
    let input = task_start(
        case,
        &init_turn,
        &op,
        GOALS[0],
        GOALS[0],
        vec![statement("fixed")],
    );
    let id = case
        .tasks
        .interpret(case.run(), &valid(input))
        .await
        .expect("start task on separate turn")
        .items
        .first()
        .expect("started item")
        .durable_task_id
        .clone()
        .expect("task id");
    Uuid7::parse(&id).expect("task uuid")
}

pub(super) fn answered_receipt_for_fence(
    case: &Case,
    task_id: &Uuid7,
    source: &Uuid7,
    item_id: &Uuid7,
    fencing_token: u64,
) -> garde::Valid<DurableTaskInputReceiptInput> {
    let mut raw = answered_receipt_input(case, task_id, source, item_id).into_inner();
    raw.fencing_token = fencing_token;
    garde::Unvalidated::new(raw)
        .validate()
        .expect("valid task-run receipt")
}

pub(super) async fn active_turn_exists(case: &Case, turn_id: &Uuid7) -> bool {
    let mut db = case.held.fixtures.database.acquire().await.expect("db");
    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM loops.active_turns WHERE id = $1)")
        .bind(turn_id)
        .fetch_one(&mut *db)
        .await
        .expect("active check")
}
