//! A run's `task_input` hands fleet-written text to an unfinished task, waking
//! it when it waits, and supports multiple bindings per source turn.

use af_core::{error_code, id::Uuid7};
use af_wire::durable_task::{DurableTaskBindingItem, DurableTaskBindingsInput};
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use afd_turns::Producer;

use super::fixture::{Case, exercise};
use super::task_tools::{continuations, started, statement, task_start, valid};

/// The `task_input` a run sends: `text` steers `task` with a fresh per-call operation id.
fn task_input(case: &Case, source: &Uuid7, task: &str, text: &str) -> DurableTaskBindingsInput {
    DurableTaskBindingsInput {
        fencing_token: case.run().fencing_token,
        source_turn_id: source.to_string(),
        operation_id: afd_db::test_util::mint_id().to_string(),
        items: vec![DurableTaskBindingItem::Steer {
            durable_task_id: task.to_owned(),
            text: text.to_owned(),
        }],
    }
}

/// Runs one statement about `task`.
async fn alter(case: &Case, statement: &'static str, task: &Uuid7) {
    sqlx::query(statement)
        .bind(task)
        .execute(
            &mut *case
                .held
                .fixtures
                .database
                .acquire()
                .await
                .expect("a connection"),
        )
        .await
        .expect("the fixture statement runs");
}

/// Leaves `task` parked in `status`, its continuation already run.
async fn parked(case: &Case, task: &Uuid7, status: &'static str) {
    alter(
        case,
        "WITH moved AS (DELETE FROM loops.active_turns WHERE durable_task_id = $1 RETURNING *) \
         INSERT INTO loops.done_turns \
           (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
            producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
            resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at, \
            settled_at, durable_task_id, durable_task_generation, durable_task_activity, \
            durable_task_activity_sequence, opening_counted, created_at) \
         SELECT id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
                producer, producer_key, payload_digest, request_json, reply_provider, \
                reply_address, resumes_turn_id, run_fence, input_run_id, input_fence, \
                opened_at, interpreted_at, clock_timestamp(), durable_task_id, \
                durable_task_generation, durable_task_activity, durable_task_activity_sequence, \
                (opened_at IS NOT NULL), created_at FROM moved",
        task,
    )
    .await;
    alter(case, status, task).await;
}

/// The items bound to `task`, and its stored status.
async fn state(case: &Case, task: &Uuid7) -> (i64, String) {
    sqlx::query_as(
        "SELECT (SELECT count(*) FROM fleet.task_items WHERE durable_task_id = $1), \
         (SELECT status FROM fleet.tasks WHERE id = $1)",
    )
    .bind(task)
    .fetch_one(
        &mut *case
            .held
            .fixtures
            .database
            .acquire()
            .await
            .expect("a connection"),
    )
    .await
    .expect("the task's items and status")
}

/// A person's later message, folded into the case's run.
async fn later_message(case: &Case, producer: Producer, actor: &str) -> Uuid7 {
    let source = case.source(producer, actor).await;
    case.assign(&source).await;
    source
}

/// A person's steer to a task parked by `status` wakes it: one input under its
/// generation and one continuation staged.
async fn woken(case: &Case, status: &'static str) {
    let task = started(case).await;
    parked(case, &task, status).await;
    let (items, _) = state(case, &task).await;
    let person = afd_turns::view::steer_actor("native_durable_task_owner");
    let source = later_message(case, Producer::Steer, &person).await;

    case.tasks
        .interpret(
            case.run(),
            &valid(task_input(case, &source, task.as_str(), "Repair it")),
        )
        .await
        .expect("a person's words join the task");

    assert_eq!(state(case, &task).await, (items + 1, "ready".to_owned()));
    assert_eq!(
        continuations(case, &task).await,
        1,
        "one continuation staged"
    );
}

#[tokio::test]
async fn a_task_input_wakes_a_waiting_task() {
    exercise(async |case| {
        woken(
            case,
            "UPDATE fleet.tasks SET status = 'waiting' WHERE id = $1",
        )
        .await;
    })
    .await;
}

#[tokio::test]
async fn a_task_input_wakes_a_blocked_task() {
    exercise(async |case| {
        woken(
            case,
            "UPDATE fleet.tasks SET status = 'blocked' WHERE id = $1",
        )
        .await;
    })
    .await;
}

#[tokio::test]
async fn a_task_input_under_a_machine_turn_is_refused() {
    exercise(async |case| {
        let task = started(case).await;
        let (items, _) = state(case, &task).await;
        let person = afd_turns::view::steer_actor("native_durable_task_owner");
        let hook = later_message(case, Producer::Webhook, &person).await;
        let machine = case
            .tasks
            .interpret(
                case.run(),
                &valid(task_input(case, &hook, task.as_str(), "Repair")),
            )
            .await;
        let spoken = later_message(case, Producer::Steer, &person).await;
        let foreign = afd_db::test_util::mint_id();
        let absent = case
            .tasks
            .interpret(
                case.run(),
                &valid(task_input(case, &spoken, foreign.as_str(), "Repair")),
            )
            .await;
        alter(
            case,
            "UPDATE fleet.tasks SET status = 'done', terminal_at = clock_timestamp() WHERE id = $1",
            &task,
        )
        .await;
        let finished = case
            .tasks
            .interpret(
                case.run(),
                &valid(task_input(case, &spoken, task.as_str(), "Repair")),
            )
            .await;

        let code = |answer: afd_fleet::Result<_>| {
            answer.err().map(|refusal: afd_fleet::Error| refusal.code())
        };
        assert_eq!(
            code(machine),
            Some(error_code::DURABLE_TASK_INPUT_AMBIGUOUS)
        );
        assert_eq!(code(absent), Some(error_code::DURABLE_TASK_NOT_FOUND));
        assert_eq!(code(finished), Some(error_code::DURABLE_TASK_NOT_FOUND));
        assert_eq!(state(case, &task).await.0, items, "no input row");
    })
    .await;
}

// Dimension 6.2 — one message reaches two tasks without UZ-DT-003.
#[tokio::test]
async fn integration_one_message_reaches_two_tasks() {
    exercise(async |case| {
        let task_a = started(case).await;
        let task_b_bound = case
            .tasks
            .interpret(
                case.run(),
                &valid(task_start(
                    case,
                    &case.held.turn_id,
                    &afd_db::test_util::mint_id(),
                    "test-fixer",
                    "Repair failing integration tests",
                    vec![statement("tests_pass")],
                )),
            )
            .await
            .expect("second task starts from the same turn");
        let task_b = Uuid7::parse(
            task_b_bound
                .items
                .first()
                .and_then(|item| item.durable_task_id.as_deref())
                .expect("task b id"),
        )
        .expect("uuid7");

        let person = afd_turns::view::steer_actor("native_durable_task_owner");
        let shared_turn = later_message(case, Producer::Steer, &person).await;

        let first = case
            .tasks
            .interpret(
                case.run(),
                &valid(task_input(
                    case,
                    &shared_turn,
                    task_a.as_str(),
                    "use pnpm, not npm",
                )),
            )
            .await
            .expect("first task input from shared turn");
        let second = case
            .tasks
            .interpret(
                case.run(),
                &valid(task_input(
                    case,
                    &shared_turn,
                    task_b.as_str(),
                    "rerun only the checkout suite",
                )),
            )
            .await
            .expect("second task input from same turn succeeds with no UZ-DT-003");

        assert!(!first.replayed);
        assert!(!second.replayed);
        let texts: Vec<(Uuid7, String)> = sqlx::query_as(
            "SELECT durable_task_id, instruction FROM fleet.task_inputs \
             WHERE fleet_id = $1 ORDER BY created_at, id",
        )
        .bind(&case.scope.fleet_id)
        .fetch_all(
            &mut *case
                .held
                .fixtures
                .database
                .acquire()
                .await
                .expect("inputs observer"),
        )
        .await
        .expect("accepted input rows");
        assert_eq!(
            texts,
            vec![
                (task_a, "use pnpm, not npm".to_owned()),
                (task_b, "rerun only the checkout suite".to_owned()),
            ]
        );
    })
    .await;
}

#[tokio::test]
async fn a_steer_refuses_stale_state_when_waiting_task_moves_before_lock() {
    use sqlx::Connection as _;

    exercise(async |case| {
        let task = started(case).await;
        parked(
            case,
            &task,
            "UPDATE fleet.tasks SET status = 'waiting' WHERE id = $1",
        )
        .await;
        let person = afd_turns::view::steer_actor("native_durable_task_owner");
        let source = later_message(case, Producer::Steer, &person).await;
        let input = valid(task_input(case, &source, task.as_str(), "Late steer"));

        let mut blocker = case
            .held
            .fixtures
            .database
            .acquire()
            .await
            .expect("blocker connection");
        let mut tx = blocker.begin().await.expect("blocker tx");
        let _locked: Uuid7 =
            sqlx::query_scalar("SELECT id FROM fleet.tasks WHERE id = $1 FOR UPDATE")
                .bind(&task)
                .fetch_one(&mut *tx)
                .await
                .expect("lock waiting task");

        let steer = case.tasks.interpret(case.run(), &input);
        let release = async move {
            let mut waited = false;
            for _ in 0..200 {
                let blocking: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM pg_stat_activity \
                     WHERE pg_backend_pid() = ANY(pg_blocking_pids(pid)))",
                )
                .fetch_one(&mut *tx)
                .await
                .expect("poll blocking pids");
                if blocking {
                    waited = true;
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            assert!(
                waited,
                "steer must reach LOCK_DURABLE_TASK while row locked"
            );
            sqlx::query(
                "UPDATE fleet.tasks SET status = 'ready', generation = generation + 1 \
                 WHERE id = $1",
            )
            .bind(&task)
            .execute(&mut *tx)
            .await
            .expect("advance task while locked");
            tx.commit().await.expect("commit advanced task");
        };

        let (result, ()) = tokio::join!(steer, release);
        let refusal = result.expect_err("stale wake must be refused");
        assert_eq!(refusal.code(), error_code::DURABLE_TASK_STALE_STATE);
    })
    .await;
}
