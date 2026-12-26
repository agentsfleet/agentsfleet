//! What a task's run and the fleet's chat read of each other: a task's run is
//! handed none of the chat, and the chat reads a task's turn as the task's.

use std::time::Duration;

use af_context::Checkpoint;
use af_core::{clock, error_code, id::Uuid7, turn::status};
use af_wire::context::ContextLoadRequest;
use af_wire::run::Turn;
use af_wire::tool_detail::{ItemKind, ItemStatus};
use af_wire::turn::TurnKind;
use afd_db::test_util::{TurnFacts, TurnSeed, mint_id};
use afd_fleet::run::ContextSave;
use afd_turns::Producer;
use serde::Deserialize as _;
use serde_json::{Value, json};

use super::super::fixture::{Case, GOALS, exercise};
use super::super::task_tools::started;
use super::{deliver_next, finish_head};

/// What the chat was asked before the task's continuation, oldest first.
const ASKED: [&str; 3] = [
    "which job failed?",
    "and the one before?",
    "start fixing lint",
];
/// What the person asks once the task has run.
const STATUS: &str = "report status";
/// What the task's run answered.
const TASK_ANSWER: &str = "Fixed 9 of 14 lint errors; next src/api";

/// A connection to the case's database.
async fn connection(case: &Case) -> sqlx::pool::PoolConnection<sqlx::Postgres> {
    case.held
        .fixtures
        .database
        .acquire()
        .await
        .expect("a connection")
}

/// The continuation turn `task` holds.
async fn continuation(case: &Case, task: &Uuid7) -> Uuid7 {
    sqlx::query_scalar(
        "SELECT id FROM loops.active_turns WHERE durable_task_id = $1 \
         UNION ALL SELECT id FROM loops.done_turns WHERE durable_task_id = $1",
    )
    .bind(task)
    .fetch_one(&mut *connection(case).await)
    .await
    .expect("the task's continuation")
}

/// The [`ASKED`] chat turns, finished and answered, stamped before the case's
/// run was issued and so before any continuation it stages.
async fn finished_chat(case: &Case) {
    for (seconds_before, message) in (1..=3).rev().zip(ASKED) {
        let turn = mint_id();
        let facts = TurnFacts {
            actor: "steer:api",
            event_type: TurnKind::Chat.as_str(),
            status: status::PROCESSED,
        };
        let request = json!({ "message": message }).to_string();
        let mut connection = connection(case).await;
        TurnSeed::new(&case.scope.fleet_id, &case.scope.workspace_id, &turn, facts)
            .request_json(&request)
            .answer_text("answered")
            .at(clock::before(
                case.held.now,
                Duration::from_secs(seconds_before),
            ))
            .insert(&mut *connection)
            .await
            .expect("seeding a finished chat turn");
    }
}

/// The chat's compacted summary, saved under the fleet's own scope.
async fn saved_summary(case: &Case) {
    let fleet = &case.scope.fleet_id;
    let document = json!({
        "format_version": 1,
        "identity": {"scope": afd_turns::context::fleet_identity(fleet),
            "model": "fixture-model", "pinned": "fixture-pinned"},
        "generation": 1, "covered_through": 1, "source_digest": "a".repeat(64),
        "summary": {"goal": "triage the nightly failures", "constraints": [], "decisions": [],
            "completed": [], "remaining": [], "references": []},
    })
    .to_string();
    sqlx::query(
        "INSERT INTO loops.compactions (thread_id, resource_version, document, created_at, \
         updated_at) VALUES ($1, 1, $2::jsonb, clock_timestamp(), clock_timestamp())",
    )
    .bind(fleet)
    .bind(document)
    .execute(&mut *connection(case).await)
    .await
    .expect("the chat's summary is saved");
}

/// Whether `delivered`'s run reads a saved summary through its context verb.
async fn reads_summary(case: &Case, delivered: &Value) -> bool {
    let run_id = delivered
        .get("run_id")
        .and_then(Value::as_str)
        .expect("the run's id");
    let fencing_token = delivered
        .get("fencing_token")
        .and_then(Value::as_u64)
        .expect("the run's fence");
    case.held
        .fixtures
        .plane()
        .load_context(
            &case.held.runner,
            &Uuid7::parse(run_id).expect("an issued run id"),
            &ContextLoadRequest { fencing_token },
            clock::now(),
        )
        .await
        .expect("the holder reads its context")
        .checkpoint
        .is_some()
}

/// `delivered`'s history, as the runner decodes it.
fn history(delivered: &Value) -> Vec<Turn<'_>> {
    Vec::deserialize(delivered.get("history").expect("a history"))
        .expect("a history the wire type decodes")
}

/// The turn `delivered` runs.
fn event(delivered: &Value) -> Option<&str> {
    delivered.pointer("/event/turn_id").and_then(Value::as_str)
}

/// Admits the person's [`STATUS`] message and delivers the chat run it opens.
async fn ask_status(case: &Case) -> (Uuid7, Value) {
    let person = afd_turns::view::steer_actor("native_durable_task_owner");
    let asked = case.source_message(Producer::Steer, &person, STATUS).await;
    (asked, deliver_next(case).await)
}

// Value: protects=a task's run is handed none of the fleet's chat, neither
// its turns nor its saved summary, while the chat run after it still is;
// fails_when=the assignment carries history for a task's continuation, or
// the context read answers a task's run the chat's summary; seam=assignment,
// the gate chain's delivery and the context verb over live Postgres.
#[tokio::test]
async fn test_integration_a_task_run_is_assigned_no_fleet_history() {
    exercise(async |case| {
        let task = started(case).await;
        finished_chat(case).await;
        saved_summary(case).await;
        finish_head(case, &case.held.turn_id).await;
        let _default = crate::test_integration_run_gates::seed::seed_provider_resolution(
            &case.held.fixtures,
            &case.held.fleet,
        )
        .await;

        let task_run = deliver_next(case).await;
        let task_history = history(&task_run);
        let task_summary = reads_summary(case, &task_run).await;
        finish_head(case, &continuation(case, &task).await).await;
        let (asked, chat_run) = ask_status(case).await;

        assert_eq!(
            task_run
                .pointer("/durable_task/durable_task_id")
                .and_then(Value::as_str),
            Some(task.as_str())
        );
        assert!(task_history.is_empty(), "{task_history:?}");
        assert!(!task_summary, "a task's run reads no chat summary");
        assert_eq!(event(&chat_run), Some(asked.as_str()));
        let carried: Vec<String> = history(&chat_run)
            .into_iter()
            .map(|turn| turn.message.into_owned())
            .collect();
        assert_eq!(carried, ASKED);
        assert!(
            reads_summary(case, &chat_run).await,
            "the chat reads its summary"
        );
    })
    .await;
}

// Value: protects=the chat reads a task's finished turn under the task's id
// and title and without the task's tool calls; fails_when=the history read
// drops the label, or carries the task run's calls into the chat;
// seam=the history read through assignment and delivery over live Postgres.
#[tokio::test]
async fn test_integration_a_chat_run_reads_a_task_turn_as_that_tasks() {
    exercise(async |case| {
        let task = started(case).await;
        let turn = continuation(case, &task).await;
        let mut connection = connection(case).await;
        sqlx::query(
            "WITH moved AS (DELETE FROM loops.active_turns WHERE id = $1 RETURNING *) \
             INSERT INTO loops.done_turns \
               (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status, \
                producer, producer_key, payload_digest, request_json, reply_provider, reply_address, \
                answer_text, resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, \
                interpreted_at, settled_at, durable_task_id, durable_task_generation, \
                durable_task_activity, durable_task_activity_sequence, opening_counted, created_at) \
             SELECT id, sequence, thread_id, fleet_id, workspace_id, kind, actor, $2, \
                    producer, producer_key, payload_digest, request_json, reply_provider, \
                    reply_address, $3, resumes_turn_id, run_fence, input_run_id, input_fence, \
                    created_at, interpreted_at, clock_timestamp(), durable_task_id, \
                    durable_task_generation, durable_task_activity, durable_task_activity_sequence, \
                    (opened_at IS NOT NULL), created_at \
             FROM moved",
        )
        .bind(&turn)
        .bind(status::PROCESSED)
        .bind(TASK_ANSWER)
        .execute(&mut *connection)
        .await
        .expect("the task's turn finishes");
        for (sequence, tool) in [(1_i64, "shell"), (2, "file_edit")] {
            sqlx::query(
                "INSERT INTO loops.items (id, thread_id, workspace_id, fleet_id, turn_id, fencing_token, \
                 sequence, kind, tool, status, arguments, truncated_arguments, output, \
                 output_line_count, truncated, created_at, updated_at) VALUES ($1, $3, $2, $3, $4, \
                 $5, $6, $7, $8, $9, '{}'::jsonb, false, 'ok', 1, false, clock_timestamp(), \
                 clock_timestamp())",
            )
            .bind(mint_id())
            .bind(&case.scope.workspace_id)
            .bind(&case.scope.fleet_id)
            .bind(&turn)
            .bind(case.held.fence.as_i64())
            .bind(sequence)
            .bind(ItemKind::ToolCall.as_str())
            .bind(tool)
            .bind(ItemStatus::Succeeded.as_str())
            .execute(&mut *connection)
            .await
            .expect("the task's run called a tool");
        }
        drop(connection);
        finish_head(case, &case.held.turn_id).await;
        let _default = crate::test_integration_run_gates::seed::seed_provider_resolution(
            &case.held.fixtures,
            &case.held.fleet,
        )
        .await;

        let (asked, chat_run) = ask_status(case).await;

        assert_eq!(event(&chat_run), Some(asked.as_str()));
        let carried = history(&chat_run);
        let tasks: Vec<&Turn<'_>> = carried.iter().filter(|turn| turn.task.is_some()).collect();
        assert_eq!(tasks.len(), 1, "one task turn: {carried:?}");
        let task_turn = tasks.first().expect("the task's turn");
        let label = task_turn.task.as_ref().expect("the task's label");
        assert_eq!(
            (label.durable_task_id.as_ref(), label.title.as_ref()),
            (task.as_str(), GOALS[0])
        );
        assert!(task_turn.calls.is_empty(), "{:?}", task_turn.calls);
        assert_eq!(task_turn.answer, TASK_ANSWER);
    })
    .await;
}

// Value: protects=a task's run cannot overwrite the fleet chat's compacted
// summary through ContextSave; fails_when=save_context ignores durable_task
// and commits generation 2 over loops.compactions; why_new=load_context
// was guarded for task runs without guarding save_context; seam=RunService
// context save over live Postgres.
#[tokio::test]
async fn test_integration_a_task_run_cannot_save_over_the_fleet_chat_summary() {
    exercise(async |case| {
        let _task = started(case).await;
        saved_summary(case).await;
        finish_head(case, &case.held.turn_id).await;
        let _default = crate::test_integration_run_gates::seed::seed_provider_resolution(
            &case.held.fixtures,
            &case.held.fleet,
        )
        .await;

        let task_run = deliver_next(case).await;
        let run_id = Uuid7::parse(
            task_run
                .get("run_id")
                .and_then(Value::as_str)
                .expect("the task run id"),
        )
        .expect("a valid task run id");
        let fence = task_run
            .get("fencing_token")
            .and_then(Value::as_u64)
            .expect("the task run fence");
        let overwrite: Checkpoint = serde_json::from_value(json!({
            "format_version": 1,
            "identity": {
                "scope": afd_turns::context::fleet_identity(&case.scope.fleet_id),
                "model": "fixture-model",
                "pinned": "fixture-pinned",
            },
            "generation": 2,
            "covered_through": 2,
            "source_digest": "b".repeat(64),
            "summary": {
                "goal": "overwritten by task run",
                "constraints": [],
                "decisions": [],
                "completed": [],
                "remaining": [],
                "references": [],
            },
        }))
        .expect("a valid checkpoint document");

        let refused = case
            .held
            .fixtures
            .plane()
            .save_context(
                &case.held.runner,
                ContextSave {
                    run_id,
                    fence,
                    resource_version: 1,
                    checkpoint: overwrite,
                },
                clock::now(),
            )
            .await
            .expect_err("a task run must not save over the chat summary");

        assert_eq!(refused.code(), error_code::RUN_STALE_FENCING_TOKEN);
        let (version, goal): (i64, String) = sqlx::query_as(
            "SELECT resource_version, document->'summary'->>'goal' \
             FROM loops.compactions WHERE thread_id = $1",
        )
        .bind(&case.scope.fleet_id)
        .fetch_one(&mut *connection(case).await)
        .await
        .expect("the chat summary stays intact");
        assert_eq!(version, 1);
        assert_eq!(goal, "triage the nightly failures");
    })
    .await;
}
