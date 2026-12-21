use af_wire::durable_task::{
    DurableTaskControlAction, DurableTaskControlResponse, DurableTaskState,
};
use serde_json::json;

use super::{SOURCE, TASK, TaskControl, TaskInput};
use crate::handler::Typed;
use crate::runtime::ToolErrorCode;
use crate::testing::{Asked, RecordingVerbs, call, run_with};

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
