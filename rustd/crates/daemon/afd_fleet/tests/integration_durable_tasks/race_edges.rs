//! Concurrency edge tests for unwaking steers (`accept/input.rs`), control
//! races (`control.rs`), and deduplicated stop reports (`stop_report.rs`).

use std::time::Duration;

use af_core::{error_code, id::Uuid7};
use af_wire::durable_task::{
    DurableTaskBindingItem, DurableTaskBindingsInput, DurableTaskBindingsResponse, DurableTaskState,
};
use afd_db::test_util::mint_id;
use afd_fleet::durable_task::{DurableTaskControl, DurableTaskLifecycle as _, DurableTaskRun};
use afd_turns::Producer;
use sqlx::Connection as _;

use super::{
    fixture::{Case, exercise},
    task_tools::{started, valid},
};

pub(super) async fn wait_for_blocked_waiter(db: &afd_db::Db, blocker_pid: i32) {
    let mut blocked = false;
    for _ in 0..150 {
        blocked = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE $1 = ANY(pg_blocking_pids(pid)))",
        )
        .bind(blocker_pid)
        .fetch_one(&mut *db.acquire().await.expect("observer"))
        .await
        .expect("check pg_blocking_pids");
        if blocked {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(blocked, "concurrent transaction never blocked on row lock");
}

#[tokio::test]
async fn unwaking_steer_race_requires_a_queued_continuation() {
    exercise(async |case| {
        let task = started(case).await;
        case.attach(&task).await;
        let person = afd_turns::view::steer_actor("steer_race_owner");
        let source = case.source(Producer::Steer, &person).await;
        case.assign(&source).await;

        let refused = race_unwaking_steer(case, &task, &source, true).await;
        assert_eq!(
            refused.expect_err("unwaking steer refused").code(),
            error_code::DURABLE_TASK_STALE_STATE
        );

        let owner = case.held.fixtures.open(afd_db::config::DbRole::Migrator).await;
        sqlx::query(
            "WITH restored AS (DELETE FROM loops.messages WHERE durable_task_id = $1 RETURNING *) \
             INSERT INTO loops.inbox \
               (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
                producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
                resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at, \
                durable_task_id, durable_task_generation, durable_task_activity, \
                durable_task_activity_sequence, created_at, updated_at) \
             SELECT id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
                    producer, producer_key, payload_digest, request_json, reply_provider, \
                    reply_address, resumes_turn_id, run_fence, input_run_id, input_fence, \
                    opened_at, interpreted_at, durable_task_id, durable_task_generation, \
                    durable_task_activity, durable_task_activity_sequence, created_at, now() \
             FROM restored",
        )
        .bind(&task)
        .execute(&mut *owner.acquire().await.expect("migrator"))
        .await
        .expect("unsettle cont");
        owner.close().await;
        sqlx::query("UPDATE fleet.durable_tasks SET status = 'running' WHERE id = $1")
            .bind(&task)
            .execute(&mut *case.held.fixtures.database.acquire().await.expect("db"))
            .await
            .expect("running");
        let accepted = race_unwaking_steer(case, &task, &source, false).await;
        accepted.expect("queued continuation allows unwaking steer");
    })
    .await;
}

async fn race_unwaking_steer(
    case: &Case,
    task: &Uuid7,
    source: &Uuid7,
    settle_continuation: bool,
) -> afd_fleet::Result<DurableTaskBindingsResponse<'static>> {
    let mut holder = case.held.fixtures.database.acquire().await.expect("holder");
    let mut tx = holder.begin().await.expect("tx");
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *tx)
        .await
        .expect("pid");
    let _: Uuid7 =
        sqlx::query_scalar("SELECT id FROM fleet.durable_tasks WHERE id = $1 FOR UPDATE")
            .bind(task)
            .fetch_one(&mut *tx)
            .await
            .expect("lock task");
    let input = valid(DurableTaskBindingsInput {
        fencing_token: case.run().fencing_token,
        source_turn_id: source.to_string(),
        operation_id: mint_id().to_string(),
        items: vec![DurableTaskBindingItem::Steer {
            durable_task_id: task.to_string(),
            text: "retry cleanly".to_owned(),
        }],
    });
    let steer_fut = case.tasks.interpret(case.run(), &input);
    let mutate = async {
        wait_for_blocked_waiter(&case.held.fixtures.database, pid).await;
        if settle_continuation {
            sqlx::query(
                "WITH moved AS (DELETE FROM loops.inbox WHERE durable_task_id = $1 RETURNING *) \
                 INSERT INTO loops.messages \
                   (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
                    producer, producer_key, payload_digest, request_json, reply_provider, \
                    reply_address, resumes_turn_id, run_fence, input_run_id, input_fence, \
                    opened_at, interpreted_at, settled_at, durable_task_id, \
                    durable_task_generation, durable_task_activity, \
                    durable_task_activity_sequence, opening_counted, created_at) \
                 SELECT id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
                        producer, producer_key, payload_digest, request_json, reply_provider, \
                        reply_address, resumes_turn_id, run_fence, input_run_id, input_fence, \
                        opened_at, interpreted_at, clock_timestamp(), durable_task_id, \
                        durable_task_generation, durable_task_activity, \
                        durable_task_activity_sequence, (opened_at IS NOT NULL), created_at \
                 FROM moved",
            )
            .bind(task)
            .execute(&mut *tx)
            .await
            .expect("settle cont");
        }
        sqlx::query("UPDATE fleet.durable_tasks SET status = 'blocked' WHERE id = $1")
            .bind(task)
            .execute(&mut *tx)
            .await
            .expect("block task");
        tx.commit().await.expect("commit");
    };
    let (result, ()) = tokio::join!(steer_fut, mutate);
    result
}

#[tokio::test]
async fn control_from_run_missing_targets_and_stale_generation_and_duplicate_stop_report() {
    exercise(async |case| {
        let task = started(case).await;
        assert_control_missing_targets(case, &task).await;
        assert_stale_resume_and_duplicate_stop_report(case, &task).await;
    })
    .await;
}

async fn assert_control_missing_targets(case: &Case, task: &Uuid7) {
    assert!(
        !case
            .tasks
            .attach_run(&case.held.run_key, task, 99)
            .await
            .expect("attach false")
    );
    assert_eq!(
        case.tasks
            .control_from_run(case.run(), &mint_id(), DurableTaskControl::Resume)
            .await
            .expect_err("missing task")
            .code(),
        error_code::DURABLE_TASK_NOT_FOUND
    );
    let ghost = mint_id();
    let bad_run = DurableTaskRun {
        runner_id: &case.held.runner,
        run_id: &ghost,
        fencing_token: 1,
    };
    case.tasks
        .control_from_run(bad_run, task, DurableTaskControl::Resume)
        .await
        .expect_err("missing run refused");
}

async fn assert_stale_resume_and_duplicate_stop_report(case: &Case, task: &Uuid7) {
    let paused = case
        .tasks
        .control_from_run(case.run(), task, DurableTaskControl::Pause)
        .await
        .expect("pause");
    let mut holder = case.held.fixtures.database.acquire().await.expect("holder");
    let mut tx = holder.begin().await.expect("tx");
    let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
        .fetch_one(&mut *tx)
        .await
        .expect("pid");
    let _: Uuid7 =
        sqlx::query_scalar("SELECT id FROM fleet.durable_tasks WHERE id = $1 FOR UPDATE")
            .bind(task)
            .fetch_one(&mut *tx)
            .await
            .expect("lock");
    let resume_fut = case
        .tasks
        .control_from_run(case.run(), task, DurableTaskControl::Resume);
    let bump = async {
        wait_for_blocked_waiter(&case.held.fixtures.database, pid).await;
        sqlx::query("UPDATE fleet.durable_tasks SET generation = generation + 1 WHERE id = $1")
            .bind(task)
            .execute(&mut *tx)
            .await
            .expect("bump gen");
        tx.commit().await.expect("commit");
    };
    let (resumed, ()) = tokio::join!(resume_fut, bump);
    assert_eq!(
        resumed.expect_err("stale generation").code(),
        error_code::DURABLE_TASK_STALE_STATE
    );

    let snap = case.tasks.read(&case.scope, task).await.expect("snap");
    assert_eq!(snap.context.generation, paused.context.generation + 1);
    let dup_key = format!("{}:{}", task.as_str(), snap.context.generation + 1);
    sqlx::query(
        "INSERT INTO loops.inbox \
            (id, thread_id, fleet_id, workspace_id, producer, producer_key, payload_digest, \
             actor, kind, status, request_json, created_at, updated_at) \
         VALUES ($1, $2, $2, $3, $4, $5, repeat('a', 64), 'durable_task_report:seed', \
             'chat', 'queued', '{\"message\":\"dup\"}'::jsonb, now(), now())",
    )
    .bind(mint_id())
    .bind(&case.scope.fleet_id)
    .bind(&case.scope.workspace_id)
    .bind(Producer::DurableTaskReport.as_str())
    .bind(&dup_key)
    .execute(&mut *case.held.fixtures.database.acquire().await.expect("db"))
    .await
    .expect("seed duplicate report turn");
    let cancelled = case
        .tasks
        .control_from_run(case.run(), task, DurableTaskControl::Cancel)
        .await
        .expect("cancel with duplicate report");
    assert_eq!(cancelled.context.state, DurableTaskState::Cancelled);
}
