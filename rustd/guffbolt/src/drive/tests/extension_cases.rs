//! Extension behavior while a turn is waiting, interrupted, or yielding.

use std::future::ready;

use guffbolt_ai::ToolSpec;
use serde_json::{Value, json};

use super::*;
use crate::RuntimeEvent;
use crate::drive::tests::fixture::Lent;
use crate::drive::tests::script::{asking, naming};
use crate::tool::{Describe, Tool, ToolFuture, ToolOutput};

#[derive(Debug)]
struct Defer(Value);

impl Describe for Defer {
    fn spec(&self) -> ToolSpec<'_> {
        ToolSpec {
            name: "defer",
            description: "Yields the turn to a timer.",
            parameters: &self.0,
        }
    }
}

impl<'c> Tool<Lent<'c>> for Defer {
    fn call<'a>(&'a self, arguments: &'a Value, _cx: Lent<'c>) -> ToolFuture<'a>
    where
        Lent<'c>: 'a,
    {
        let summary = arguments
            .get("summary")
            .and_then(Value::as_str)
            .unwrap_or_default();
        Box::pin(ready(ToolOutput::yield_turn(summary)))
    }
}

#[tokio::test]
async fn an_extension_only_reads_the_answer_after_background_work_settles() {
    let mut run = Scripted::new([
        answer("Waiting."),
        answer("Finished."),
        answer("Confirmed."),
    ]);
    run.runtime
        .push_back(Some(RuntimeEvent::Child("Child completed".to_owned())));
    run.during.insert(2, vec!["Please confirm"]);
    let mut extension = Recording::default();

    let ending = drive(&mut run, &mut extension, &mut crate::DriveState::default()).await;

    assert_eq!(answered(&ending), Some("Finished.\n\nConfirmed."));
    assert!(run.call_read(1, "Child completed"));
    assert!(run.call_read(2, "Please confirm"));
    assert_eq!(
        extension
            .seen
            .iter()
            .filter(|event| event.starts_with("answer "))
            .collect::<Vec<_>>(),
        ["answer Finished.", "answer Confirmed."]
    );
}

#[tokio::test]
async fn an_extension_keeps_an_already_written_answer_when_the_runtime_reports_no_event() {
    let mut run = Scripted::new([answer("Finished.")]);
    run.runtime.push_back(None);
    let mut extension = Recording::default();

    let ending = drive(&mut run, &mut extension, &mut crate::DriveState::default()).await;

    assert_eq!(answered(&ending), Some("Finished."));
    assert_eq!(extension.seen, ["before 1", "step 0", "answer Finished."]);
}

#[tokio::test]
async fn an_inbox_notification_wakes_the_extension_loop_only_when_it_has_input() {
    for input in [None, Some("read this follow-up")] {
        let mut run = Scripted::new([answer("Waiting."), answer("Followed up.")]);
        run.runtime.push_back(Some(RuntimeEvent::InboxReady));
        if let Some(text) = input {
            run.during.insert(1, vec![text]);
        }
        let mut extension = Recording::default();

        let ending = drive(&mut run, &mut extension, &mut crate::DriveState::default()).await;

        if let Some(text) = input {
            assert_eq!(answered(&ending), Some("Followed up."));
            assert!(run.call_read(1, text));
        } else {
            assert_eq!(answered(&ending), Some("Waiting."));
            assert_eq!(run.sent().len(), 1);
        }
    }
}

#[tokio::test]
async fn a_blank_later_response_adds_no_answer_when_background_work_runs_out() {
    for active in [false, true] {
        let mut run = Scripted::new([calling(1), answer(" ")]);
        if active {
            run.runtime.push_back(None);
        }
        let mut extension = Recording::default();

        let ending = drive(&mut run, &mut extension, &mut crate::DriveState::default()).await;

        assert_eq!(answered(&ending), Some(""));
        assert_eq!(run.sent().len(), 2);
    }
}

#[tokio::test]
async fn stopping_during_a_tool_call_ends_the_step_without_an_after_group_hook() {
    let mut run = Scripted::new([calling(2)]);
    run.stop_after_calls = Some(0);
    let mut extension = Recording::default();

    let ending = drive(&mut run, &mut extension, &mut crate::DriveState::default()).await;

    assert!(matches!(ending, Ending::Stopped));
    assert_eq!(run.dispatched().len(), 1);
    assert_eq!(run.results(), 0);
    assert_eq!(extension.seen, ["before 1", "step 2"]);
}

#[tokio::test]
async fn a_stop_immediately_after_the_model_answers_leaves_the_runtime_event_unread() {
    let mut run = Scripted::new([answer("Waiting.")]);
    run.runtime
        .push_back(Some(RuntimeEvent::Child("Child completed".to_owned())));
    let mut extension = Recording {
        step_action: Some(StepAction::Cancel),
        ..Recording::default()
    };

    let ending = drive(&mut run, &mut extension, &mut crate::DriveState::default()).await;

    assert!(matches!(ending, Ending::Stopped));
    assert_eq!(run.sent().len(), 1);
    assert_eq!(run.runtime.len(), 1);
    assert_eq!(extension.seen, ["before 1", "step 0"]);
}

#[tokio::test]
async fn a_blank_first_response_stays_a_failure_with_a_custom_extension() {
    let mut run = Scripted::new([answer(" \t")]);
    let mut extension = Recording::default();

    let ending = drive(&mut run, &mut extension, &mut crate::DriveState::default()).await;

    assert!(matches!(ending, Ending::Failed(Failure::Silent)));
    assert_eq!(extension.seen, ["before 1", "step 0"]);
    assert_eq!(run.messages(), [user("deploy the fix")]);
}

#[tokio::test]
async fn a_question_takes_precedence_over_an_armed_timer_in_the_same_step() {
    let mut run = Scripted::new([naming([
        ("defer", json!({"summary": "timer armed"})),
        asking("Which build?"),
    ])])
    .offering(Box::new(Defer(json!({ "type": "object" }))));
    let mut extension = Recording::default();

    let ending = drive(&mut run, &mut extension, &mut crate::DriveState::default()).await;

    assert!(matches!(ending, Ending::Waiting(question) if question.question == "Which build?"));
    assert_eq!(run.results(), 1, "the timer result is still recorded");
    assert_eq!(extension.seen, ["before 1", "step 2"]);
}

#[tokio::test]
async fn the_first_timer_yields_the_turn_and_both_timer_results_are_recorded() {
    let mut run = Scripted::new([naming([
        ("defer", json!({"summary": "first timer armed"})),
        ("defer", json!({"summary": "second timer armed"})),
    ])])
    .offering(Box::new(Defer(json!({ "type": "object" }))));
    let mut extension = Recording::default();

    let ending = drive(&mut run, &mut extension, &mut crate::DriveState::default()).await;

    assert!(
        matches!(ending, Ending::Sleeping(timer) if timer.call_id == "call-1-0" && timer.summary == "first timer armed")
    );
    assert_eq!(run.results(), 2);
    assert_eq!(extension.seen, ["before 1", "step 2"]);
}

#[tokio::test]
async fn an_extension_observes_no_step_when_the_model_fails_or_is_stopped_while_streaming() {
    for (cue, expected) in [(Cue::Fail, "failed"), (Cue::Stop, "stopped")] {
        let mut run = Scripted::new([cue]);
        let mut extension = Recording::default();

        let ending = drive(&mut run, &mut extension, &mut crate::DriveState::default()).await;

        assert_eq!(ending.kind(), expected);
        assert_eq!(run.sent().len(), 1);
        assert_eq!(extension.seen, ["before 1"]);
    }
}

#[tokio::test]
async fn a_window_refusal_and_an_already_stopped_loop_do_not_send_the_extension_a_step() {
    for stopped in [false, true] {
        let mut run = Scripted::new([answer("unreachable")]);
        if stopped {
            run.stop.cancel();
        } else {
            run.window_fails = true;
        }
        let mut extension = Recording::default();

        let ending = drive(&mut run, &mut extension, &mut crate::DriveState::default()).await;

        assert_eq!(ending.kind(), if stopped { "stopped" } else { "failed" });
        assert_eq!(run.sent().len(), 0);
        assert_eq!(extension.seen, ["before 1"]);
    }
}
