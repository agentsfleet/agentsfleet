//! A run's `task_start` binds model-written objectives to ready tasks and their
//! continuations, keyed per call (`operation_id`), from human or report turns.

use af_core::{error_code, id::Uuid7};
use af_wire::decision::NoulCriteria;
use af_wire::durable_task::{
    DurableTaskBindingItem, DurableTaskBindingsInput, DurableTaskRequestedTarget, DurableTaskState,
    DurableTaskStatement,
};
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use afd_turns::Producer;

use super::fixture::{Case, GOALS, exercise};

/// One completion statement a task is started with.
pub(super) fn statement(id: &str) -> DurableTaskStatement {
    DurableTaskStatement {
        id: id.to_owned(),
        question: "Does the repaired code pass its regression?".to_owned(),
        criteria: NoulCriteria {
            yes: "The regression passes at the current head.".to_owned(),
            no: "It fails, or current evidence is missing.".to_owned(),
        },
    }
}

/// The `task_start` a run sends under `source` with a fresh `operation_id`.
pub(super) fn task_start(
    case: &Case,
    source: &Uuid7,
    operation_id: &Uuid7,
    title: &str,
    objective: &str,
    statements: Vec<DurableTaskStatement>,
) -> DurableTaskBindingsInput {
    DurableTaskBindingsInput {
        fencing_token: case.run().fencing_token,
        source_turn_id: source.to_string(),
        operation_id: operation_id.to_string(),
        items: vec![DurableTaskBindingItem::NewWork {
            title: title.to_owned(),
            objective: objective.to_owned(),
            target: DurableTaskRequestedTarget::ApiOnly,
            statements,
        }],
    }
}

/// `input` as the run verb's extractor proves it.
pub(super) fn valid(input: DurableTaskBindingsInput) -> garde::Valid<DurableTaskBindingsInput> {
    garde::Unvalidated::new(input)
        .validate()
        .expect("a binding inside its bounds")
}

/// The task `case`'s head message starts for its first goal.
pub(super) async fn started(case: &Case) -> Uuid7 {
    started_with_op(case, &afd_db::test_util::mint_id()).await
}

async fn started_with_op(case: &Case, op: &Uuid7) -> Uuid7 {
    let input = task_start(
        case,
        &case.held.turn_id,
        op,
        GOALS[0],
        GOALS[0],
        vec![statement("fixed")],
    );
    let bound = case
        .tasks
        .interpret(case.run(), &valid(input))
        .await
        .expect("a person's message starts a task");
    let task = bound
        .items
        .first()
        .and_then(|item| item.durable_task_id.as_deref());
    Uuid7::parse(task.expect("the item owns a task")).expect("a task id")
}

/// The unsettled continuation turns `task` holds.
pub(super) async fn continuations(case: &Case, task: &Uuid7) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM loops.active_turns WHERE durable_task_id = $1")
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
        .expect("the task's continuations")
}

/// The decision calls the case's fleet made.
pub(super) async fn decision_calls(case: &Case) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM runner.decision_calls WHERE fleet_id = $1")
        .bind(&case.held.fleet)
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
        .expect("the fleet's decision calls")
}

#[tokio::test]
async fn a_task_start_writes_a_ready_task_and_its_continuation() {
    exercise(async |case| {
        let task = started(case).await;

        let read = case
            .tasks
            .read(&case.scope, &task)
            .await
            .expect("the task reads");
        assert_eq!(read.context.state, DurableTaskState::Ready);
        let names: Vec<&str> = read
            .context
            .questions
            .iter()
            .map(|q| q.name.as_str())
            .collect();
        assert_eq!(names, ["goal.fixed"]);
        assert_eq!(continuations(case, &task).await, 1);
        let bound: Option<Uuid7> =
            sqlx::query_scalar("SELECT durable_task_id FROM loops.runs WHERE id = $1")
                .bind(&case.held.run_key)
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
                .expect("the calling run");
        assert_eq!(bound, None, "the calling run stays an ordinary run");
        assert_eq!(decision_calls(case).await, 0);
    })
    .await;
}

// Dimension 6.3 — a report turn may start and steer tasks; webhook, schedule,
// and automation turns are refused with UZ-DT-007.
#[tokio::test]
async fn test_integration_a_report_turn_may_start_a_task() {
    exercise(async |case| {
        let existing = started(case).await;
        let report_source = case
            .source(
                Producer::DurableTaskReport,
                &format!("durable_task:{existing}"),
            )
            .await;
        case.assign(&report_source).await;

        let start_call = task_start(
            case,
            &report_source,
            &afd_db::test_util::mint_id(),
            "Follow-up task",
            "Run integration suite after lint fix",
            vec![statement("follow_up")],
        );
        let started_from_report = case
            .tasks
            .interpret(case.run(), &valid(start_call))
            .await
            .expect("report turn starts a task");
        assert!(!started_from_report.replayed);

        let steer_call = DurableTaskBindingsInput {
            fencing_token: case.run().fencing_token,
            source_turn_id: report_source.to_string(),
            operation_id: afd_db::test_util::mint_id().to_string(),
            items: vec![DurableTaskBindingItem::Steer {
                durable_task_id: existing.to_string(),
                text: "Verify against new report findings".to_owned(),
            }],
        };
        let steered_from_report = case
            .tasks
            .interpret(case.run(), &valid(steer_call))
            .await
            .expect("report turn steers a task");
        assert!(!steered_from_report.replayed);

        let person = afd_turns::view::steer_actor("native_durable_task_owner");
        for (producer, actor) in [
            (Producer::Webhook, person.as_str()),
            (Producer::ScheduleFire, person.as_str()),
            (Producer::Steer, "service:automation"),
        ] {
            let source = case.source(producer, actor).await;
            case.assign(&source).await;
            let before = case.counts().await;
            let start_call = task_start(
                case,
                &source,
                &afd_db::test_util::mint_id(),
                GOALS[0],
                GOALS[0],
                vec![statement("fixed")],
            );
            let bad_steer = DurableTaskBindingsInput {
                fencing_token: case.run().fencing_token,
                source_turn_id: source.to_string(),
                operation_id: afd_db::test_util::mint_id().to_string(),
                items: vec![DurableTaskBindingItem::Steer {
                    durable_task_id: existing.to_string(),
                    text: "disallowed webhook steer".to_owned(),
                }],
            };
            let start = case.tasks.interpret(case.run(), &valid(start_call)).await;
            if producer == Producer::Steer {
                assert_eq!(
                    start.expect_err("machine steer").code(),
                    error_code::DURABLE_TASK_INPUT_AMBIGUOUS
                );
                assert_eq!(case.counts().await.0, before.0);
            } else {
                start.expect("event starts a task");
                assert_eq!(case.counts().await.0, before.0 + 1);
            }
            let refused = case.tasks.interpret(case.run(), &valid(bad_steer)).await;
            assert_eq!(
                refused.expect_err("event cannot steer another task").code(),
                error_code::DURABLE_TASK_INPUT_AMBIGUOUS
            );
        }
    })
    .await;
}

#[tokio::test]
async fn a_task_start_under_an_unheld_turn_or_no_statements_is_refused() {
    exercise(async |case| {
        let person = afd_turns::view::steer_actor("native_durable_task_owner");
        let unheld = case.source(Producer::Steer, &person).await;
        let foreign = task_start(
            case,
            &unheld,
            &afd_db::test_util::mint_id(),
            GOALS[0],
            GOALS[0],
            vec![statement("fixed")],
        );
        let refused = case.tasks.interpret(case.run(), &valid(foreign)).await;
        assert_eq!(
            refused.err().map(|refusal| refusal.code()),
            Some(error_code::DURABLE_TASK_STALE_STATE)
        );
        let empty = task_start(
            case,
            &case.held.turn_id,
            &afd_db::test_util::mint_id(),
            GOALS[0],
            GOALS[0],
            Vec::new(),
        );
        garde::Unvalidated::new(empty)
            .validate()
            .expect_err("an empty statement list is out of bounds");
        assert_eq!(case.counts().await.0, 0, "no task row");
    })
    .await;
}

#[tokio::test]
async fn a_replayed_operation_id_returns_the_first_task_and_a_conflicting_one_fails() {
    exercise(async |case| {
        let op = afd_db::test_util::mint_id();
        let first = started_with_op(case, &op).await;
        let conflicting = task_start(
            case,
            &case.held.turn_id,
            &op,
            GOALS[1],
            GOALS[1],
            vec![statement("other")],
        );
        let same = task_start(
            case,
            &case.held.turn_id,
            &op,
            GOALS[0],
            GOALS[0],
            vec![statement("fixed")],
        );

        let refused = case.tasks.interpret(case.run(), &valid(conflicting)).await;
        let replay = case
            .tasks
            .interpret(case.run(), &valid(same))
            .await
            .expect("the same call is answered");

        assert_eq!(
            refused.err().map(|refusal| refusal.code()),
            Some(error_code::DURABLE_TASK_REPLAY_CONFLICT)
        );
        assert!(replay.replayed);
        let task = replay
            .items
            .first()
            .and_then(|item| item.durable_task_id.as_deref());
        assert_eq!(task, Some(first.as_str()));
        assert_eq!(case.counts().await.0, 1, "one task");
    })
    .await;
}
