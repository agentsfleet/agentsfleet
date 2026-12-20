//! The task tools: one per-call item with model-written text or objective,
//! `task_control`, the task read back, and each refusal as `[kind] sentence`.

use af_core::error_code;
use af_core::problem::Problem;
use af_wire::decision::NoulCriteria;
use af_wire::durable_task::{
    DurableTaskBindingItem, DurableTaskBindingsResponse, DurableTaskControlAction,
    DurableTaskControlResponse, DurableTaskInputAction, DurableTaskItemBinding,
    DurableTaskRequestedTarget, DurableTaskState, DurableTaskStatement,
};
use guffbolt::ToolOutput;
use serde_json::json;

use super::{TaskControl, TaskInput, TaskStart};
use crate::handler::{Handler, Typed};
use crate::runtime::ToolErrorCode;
use crate::testing::{Asked, RecordingVerbs, call, run_with};
use crate::verbs::Unanswered;

/// The person's message the suite's calls name.
const SOURCE: &str = "0190d5c2-7e1a-7000-8000-00000000a0a1";
/// The task the daemon answers with.
const TASK: &str = "0190d5c2-7e1a-7000-8000-00000000b0b2";

/// What a binding answers with.
type Bound = Result<DurableTaskBindingsResponse<'static>, Unanswered>;

/// Calls `handler` with `arguments` through verbs answering a binding `bound`.
async fn called<H: Handler>(
    handler: H,
    bound: Bound,
    arguments: serde_json::Value,
) -> (ToolOutput, Vec<Asked>) {
    let verbs = RecordingVerbs::answering(Ok(String::new()), Ok(true)).binding(bound);
    let run = run_with(&verbs);
    *run.task_source.lock().await = Some(af_wire::run::TaskSource {
        turn_id: SOURCE.to_owned(),
        bytes: 38,
    });
    let output = call(&*Typed::boxed(handler), &run, arguments).await;
    (output, verbs.asked())
}

/// The daemon's answer for one item that `action` bound to [`TASK`].
fn answered(
    action: DurableTaskInputAction,
    replayed: bool,
) -> DurableTaskBindingsResponse<'static> {
    DurableTaskBindingsResponse {
        items: vec![DurableTaskItemBinding {
            item_id: "item".to_owned(),
            durable_task_id: Some(TASK.to_owned()),
            durable_task_generation: Some(1),
            action,
            applies_here: false,
            input_sequence: None,
        }],
        current_durable_task: None,
        execution_deadline: None,
        replayed,
    }
}

/// A start naming PR 88, with `statements`.
fn start(statements: &serde_json::Value) -> serde_json::Value {
    json!({"title": "Fix the null-cart error", "objective": "Fix the null-cart error on PR 88",
        "source_turn_id": SOURCE,
        "target": {"kind": "existing_pr", "repository": "acme/shop", "number": 88},
        "statements": statements})
}

/// One statement, as the model writes it.
fn checks_green() -> serde_json::Value {
    json!([{"id": "checks-green", "question": "Do PR 88's required checks pass on its head?",
        "yes": "Every required check passed on the head commit.",
        "no": "A required check failed or has not run."}])
}

/// A start posts one new-work item with the model's written objective and a
/// valid per-call `UUIDv7` operation id, and the model reads that the task runs
/// on its own.
#[tokio::test]
async fn a_task_start_posts_one_new_work_item_with_its_objective() {
    let (output, asked) = called(
        TaskStart,
        Ok(answered(DurableTaskInputAction::NewWork, false)),
        start(&checks_green()),
    )
    .await;

    assert_eq!(
        output.text,
        format!(
            "Started task {TASK}. Its first run follows this one, and it is judged done against \
             its statements; this run goes on as before."
        )
    );
    let expected = vec![DurableTaskBindingItem::NewWork {
        title: "Fix the null-cart error".to_owned(),
        objective: "Fix the null-cart error on PR 88".to_owned(),
        target: DurableTaskRequestedTarget::ExistingPr {
            repository: "acme/shop".to_owned(),
            number: 88,
        },
        statements: vec![DurableTaskStatement {
            id: "checks-green".to_owned(),
            question: "Do PR 88's required checks pass on its head?".to_owned(),
            criteria: NoulCriteria {
                yes: "Every required check passed on the head commit.".to_owned(),
                no: "A required check failed or has not run.".to_owned(),
            },
        }],
    }];
    assert!(
        matches!(
            asked.as_slice(),
            [Asked::Bindings(binding)]
                if binding.fencing_token == 0
                    && binding.source_turn_id == SOURCE
                    && af_core::id::Uuid7::parse(&binding.operation_id).is_ok()
                    && binding.items == expected
        ),
        "expected one binding matching the task start, got {asked:?}"
    );
}

#[tokio::test]
async fn task_start_defaults_source_turn_id_from_the_run() {
    let (output, asked) = called(
        TaskStart,
        Ok(answered(DurableTaskInputAction::NewWork, false)),
        json!({
            "title": "Fix café",
            "objective": "Fix café lint errors",
            "target": {"kind": "api_only"},
            "statements": checks_green()
        }),
    )
    .await;
    assert_eq!(output.error_code, None);
    assert!(
        matches!(
            asked.as_slice(),
            [Asked::Bindings(binding)] if binding.source_turn_id == SOURCE
                && matches!(
                    binding.items.as_slice(),
                    [DurableTaskBindingItem::NewWork { objective, .. }] if objective == "Fix café lint errors"
                )
        ),
        "one binding using the default turn, got {asked:?}"
    );
}

/// A start the daemon refuses reaches the model as its kind and the registry code's sentence.
#[tokio::test]
async fn a_refused_task_start_returns_its_kind_and_sentence() {
    for code in [
        error_code::DURABLE_TASK_INPUT_AMBIGUOUS,
        error_code::DURABLE_TASK_LIMIT_EXHAUSTED,
    ] {
        let (output, _asked) = called(
            TaskStart,
            Err(Unanswered::Refused(Some(code))),
            start(&checks_green()),
        )
        .await;

        assert_eq!(
            output.text,
            format!(
                "[agentsfleetd_refused] {}: {}",
                code.as_str(),
                Problem::of(code).hint()
            ),
            "{code:?}"
        );
        assert_eq!(output.asks, None);
    }
}

/// A start with no statement, a blank one, two sharing an id, or an empty
/// objective breaks a bound the wire declares and never leaves the runner.
#[tokio::test]
async fn a_start_the_wire_bounds_refuse_sends_nothing() {
    let blank = json!([{"id": "a", "question": "  ", "yes": "y", "no": "n"}]);
    let twice = json!([{"id": "a", "question": "q", "yes": "y", "no": "n"},
        {"id": "a", "question": "r", "yes": "y", "no": "n"}]);
    let mut empty_objective = start(&checks_green());
    if let Some(fields) = empty_objective.as_object_mut() {
        fields.insert("objective".to_owned(), json!(""));
    }
    for arguments in [
        start(&json!([])),
        start(&blank),
        start(&twice),
        empty_objective,
    ] {
        let (output, asked) = called(
            TaskStart,
            Ok(answered(DurableTaskInputAction::NewWork, false)),
            arguments.clone(),
        )
        .await;

        assert_eq!(
            output.error_code,
            Some(ToolErrorCode::InvalidArguments.into()),
            "{arguments}"
        );
        assert_eq!(asked, [], "{arguments}");
    }
}

/// The same start again reads as the first task, not a second.
#[tokio::test]
async fn a_replayed_start_reads_as_the_same_task() {
    let (output, _asked) = called(
        TaskStart,
        Ok(answered(DurableTaskInputAction::NewWork, true)),
        start(&checks_green()),
    )
    .await;

    assert_eq!(
        output.text,
        format!("This call already started task {TASK}; it is the same task.")
    );
}

/// An input posts one steer item carrying the fleet's written text for the
/// named task, and a bad task id or empty text is refused here.
#[tokio::test]
async fn a_task_input_posts_one_steer_item_with_text() {
    let steer = json!({"durable_task_id": TASK, "text": "use pnpm, not npm"});
    let (output, asked) = called(
        TaskInput,
        Ok(answered(DurableTaskInputAction::Steer, false)),
        steer,
    )
    .await;

    assert_eq!(
        output.text,
        format!("Handed this text to task {TASK}; it reads it at its next step.")
    );
    let items: Vec<Vec<DurableTaskBindingItem>> = asked
        .iter()
        .filter_map(|asked| match asked {
            Asked::Bindings(input) => Some(input.items.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(
        items,
        [vec![DurableTaskBindingItem::Steer {
            durable_task_id: TASK.to_owned(),
            text: "use pnpm, not npm".to_owned(),
        }]]
    );
    assert_eq!(asked.len(), 1);

    let (refused, asked) = called(
        TaskInput,
        Ok(answered(DurableTaskInputAction::Steer, false)),
        json!({"durable_task_id": "the-pr-task", "text": "use pnpm"}),
    )
    .await;
    assert_eq!(
        refused.error_code,
        Some(ToolErrorCode::InvalidArguments.into())
    );
    assert_eq!(asked, []);
}

/// The same input again reads as already handed over, and an answer that
/// bound nothing says so rather than naming a task.
#[tokio::test]
async fn a_replayed_input_and_an_empty_binding_read_as_what_happened() {
    let steer = json!({"durable_task_id": TASK, "text": "use pnpm"});
    let empty = DurableTaskBindingsResponse {
        items: Vec::new(),
        ..answered(DurableTaskInputAction::Steer, false)
    };

    let (replayed, _asked) = called(
        TaskInput,
        Ok(answered(DurableTaskInputAction::Steer, true)),
        steer.clone(),
    )
    .await;
    let (unbound, _asked) = called(TaskInput, Ok(empty), steer).await;

    assert_eq!(
        replayed.text,
        format!("This text was already handed to task {TASK}.")
    );
    assert_eq!(unbound.text, "agentsfleetd bound nothing for this call");
}

/// `task_control` forwards pause/resume/cancel and refuses invalid ids or actions locally.
#[tokio::test]
async fn task_control_forwards_action_and_refuses_bad_arguments() {
    let verbs = RecordingVerbs::answering(Ok(String::new()), Ok(true)).controlling(Ok(
        DurableTaskControlResponse {
            durable_task_id: TASK.to_owned(),
            state: DurableTaskState::Paused,
            generation: 2,
        },
    ));
    let run = run_with(&verbs);
    let tool = Typed::boxed(TaskControl);
    let ok = call(
        &*tool,
        &run,
        json!({"durable_task_id": TASK, "action": "pause"}),
    )
    .await;
    assert_eq!(ok.error_code, None);
    assert_eq!(
        ok.text,
        format!("Task {TASK} is now paused (generation 2).")
    );
    assert_eq!(
        verbs.asked(),
        [Asked::Control {
            durable_task_id: TASK.to_owned(),
            action: DurableTaskControlAction::Pause,
        }]
    );

    let bad = call(
        &*tool,
        &run,
        json!({"durable_task_id": "not-a-uuid", "action": "pause"}),
    )
    .await;
    assert_eq!(bad.error_code, Some(ToolErrorCode::InvalidArguments.into()));
    let unknown = call(
        &*tool,
        &run,
        json!({"durable_task_id": TASK, "action": "restart"}),
    )
    .await;
    assert_eq!(
        unknown.error_code,
        Some(ToolErrorCode::InvalidArguments.into())
    );
    assert_eq!(verbs.asked().len(), 1);
}

#[tokio::test]
async fn task_input_refuses_when_call_number_was_not_opened() {
    let verbs = RecordingVerbs::answering(Ok(String::new()), Ok(true));
    let run = run_with(&verbs);
    *run.task_source.lock().await = Some(af_wire::run::TaskSource {
        turn_id: SOURCE.to_owned(),
        bytes: 38,
    });
    let call_ref = guffbolt::CallRef {
        step: 1,
        index: 0,
        call_id: "unopened-call".to_owned(),
    };
    let context = crate::runtime::ToolContext {
        agent: None,
        run: &run,
        call_ref: &call_ref,
    };
    let tool = Typed::boxed(TaskInput);
    let refused = tool
        .call(&json!({"durable_task_id": TASK, "text": "hello"}), context)
        .await;
    assert_eq!(
        refused.error_code,
        Some(ToolErrorCode::AgentsfleetdRefused.into())
    );
}
