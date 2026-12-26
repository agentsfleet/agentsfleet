//! `guffbolt`'s unified `schedule` tool and `message` built over the run's
//! verbs: each onto its verb, masked, proved, and refused with its code.

#![expect(
    clippy::panic,
    reason = "test target: a call the tool did not make should fail the test loudly"
)]

use af_wire::schedule_verb::TimerCancelCondition;
use serde_json::{Value, json};

use crate::catalog::HTTP_REQUEST;
use crate::runtime::ToolErrorCode;
use crate::testing::{
    Asked, MINTED, OwnedCall, RecordingVerbs, RunFixture, call, call_built, replying, run_with,
    sending,
};
use crate::verbs::Unanswered;
use guffbolt::ToolOutput;

/// A timer id, as `schedule(action: "list")` names one.
const TIMER_ID: &str = "0199a0b0-0000-7000-8000-0000000000aa";
/// A sender id for `timer_condition = "sender"`.
const SENDER_ID: &str = "0199a0b0-0000-7000-8000-0000000000bb";

/// What the fake answers every timers call with.
const ANSWER: &str =
    r#"{"timer_id":"0199a0b0-0000-7000-8000-0000000000aa","fire_at":"2026-10-05T00:05:00Z"}"#;

async fn asked(name: &str, arguments: Value) -> (Vec<Asked>, ToolOutput) {
    let verbs = RecordingVerbs::answering(Ok(ANSWER.to_owned()), Ok(true));
    let run = run_with(&verbs);
    let output = call_built(&run, name, arguments).await;
    (verbs.asked(), output)
}

async fn the_call(arguments: Value) -> (OwnedCall, ToolOutput) {
    let (asked, output) = asked("schedule", arguments).await;
    assert_eq!(
        output.text, ANSWER,
        "the daemon's answer reaches the model as it came"
    );
    match asked.as_slice() {
        [Asked::Schedules(made)] => (made.clone(), output),
        other => panic!("one schedules call, not {other:?}"),
    }
}

#[tokio::test]
async fn test_schedule_tool_maps_onto_timer_verbs() {
    let (one_shot, one_shot_out) = the_call(json!({
        "duration_seconds": 45,
        "prompt": "check ci",
        "timer_condition": "sender",
        "cancel_sender_id": SENDER_ID
    }))
    .await;
    assert!(one_shot_out.yields_turn());
    assert_eq!(
        one_shot,
        OwnedCall::Create {
            prompt: "check ci".to_owned(),
            duration_seconds: Some(45),
            timer_condition: Some(TimerCancelCondition::Sender),
            cancel_sender_id: Some(SENDER_ID.to_owned()),
            cron_expression: None,
            timezone: None,
            exact_timing: false,
            max_iterations: None,
            daemon: false,
        }
    );

    let (cron, cron_out) = the_call(json!({
        "cron_expression": "0 9 * * 1",
        "timezone": "Asia/Kolkata",
        "prompt": "weekly check",
        "exact_timing": true,
        "max_iterations": 5,
        "persistent": true
    }))
    .await;
    assert!(!cron_out.yields_turn());
    assert_eq!(
        cron,
        OwnedCall::Create {
            prompt: "weekly check".to_owned(),
            duration_seconds: None,
            timer_condition: None,
            cancel_sender_id: None,
            cron_expression: Some("0 9 * * 1".to_owned()),
            timezone: Some("Asia/Kolkata".to_owned()),
            exact_timing: true,
            max_iterations: Some(5),
            daemon: true,
        }
    );

    let (list, _) = the_call(json!({"action": "list"})).await;
    assert_eq!(list, OwnedCall::List(None));
    let (rest, _) = the_call(json!({"action": "list", "starting_after": "page-2"})).await;
    assert_eq!(rest, OwnedCall::List(Some("page-2".to_owned())));

    let (cancel, _) = the_call(json!({"action": "cancel", "timer_id": TIMER_ID})).await;
    assert_eq!(cancel, OwnedCall::Cancel(TIMER_ID.to_owned()));
}

#[tokio::test]
async fn an_empty_answer_reads_done() {
    let verbs = RecordingVerbs::answering(Ok(String::new()), Ok(true));
    let run = run_with(&verbs);

    let output = call_built(
        &run,
        "schedule",
        json!({"action": "cancel", "timer_id": TIMER_ID}),
    )
    .await;

    assert_eq!((output.text.as_str(), output.error_code), ("done", None));
}

#[tokio::test]
async fn a_minted_token_is_masked_out_of_a_timer_prompt_and_message() {
    let fixture = RunFixture::new();
    let verbs = RecordingVerbs::answering(Ok(ANSWER.to_owned()), Ok(true));
    let run = fixture.run_reaching(&verbs);
    let (minting, _sent) = replying(200, "ok");
    let read = json!({
        "url": "https://api.github.com/repos/acme/widgets/",
    });
    let request = sending(&HTTP_REQUEST, minting);
    assert_eq!(call(&request, &run, read).await.error_code, None);

    let leaky = format!("retry with {MINTED}");
    for (name, arguments) in [
        ("schedule", json!({"duration_seconds": 30, "prompt": leaky})),
        (
            "schedule",
            json!({"cron_expression": "0 9 * * 1", "prompt": leaky}),
        ),
        ("message", json!({"text": leaky})),
    ] {
        let output = call_built(&run, name, arguments).await;
        assert_eq!(output.error_code, None, "{name}: {}", output.text);
    }
    let left: Vec<String> = verbs
        .asked()
        .into_iter()
        .filter_map(|asked| match asked {
            Asked::Schedules(OwnedCall::Create { prompt, .. }) | Asked::Message(prompt) => {
                Some(prompt)
            }
            _other => None,
        })
        .collect();
    assert_eq!(left.len(), 3, "{left:?}");
    for text in left {
        assert!(!text.contains(MINTED), "{text}");
        assert!(text.contains("«secret:github.token»"), "{text}");
    }
}

#[tokio::test]
async fn malformed_timer_and_sender_ids_never_leave() {
    for id in ["../../memory", "", "０１９９", "0199a0b0"] {
        let (asked_cancel, out_cancel) =
            asked("schedule", json!({"action": "cancel", "timer_id": id})).await;
        assert_eq!(
            out_cancel.error_code,
            Some(ToolErrorCode::InvalidArguments.into()),
            "cancel {id:?}"
        );
        assert!(asked_cancel.is_empty(), "cancel sent call for {id:?}");

        let (asked_sender, out_sender) = asked(
            "schedule",
            json!({
                "duration_seconds": 10,
                "prompt": "ping",
                "timer_condition": "sender",
                "cancel_sender_id": id
            }),
        )
        .await;
        assert_eq!(
            out_sender.error_code,
            Some(ToolErrorCode::InvalidArguments.into()),
            "sender {id:?}"
        );
        assert!(asked_sender.is_empty(), "sender sent call for {id:?}");
    }
}

#[tokio::test]
async fn a_refusal_reaches_the_model_with_its_code() {
    let verbs = RecordingVerbs::answering(
        Err(Unanswered::Refused(Some(
            af_core::error_code::SCHEDULE_NOT_RUNNABLE,
        ))),
        Ok(true),
    );
    let run = run_with(&verbs);

    let output = call_built(
        &run,
        "schedule",
        json!({"cron_expression": "0 9 * * 1", "prompt": "weekly"}),
    )
    .await;

    assert_eq!(
        output.error_code,
        Some(ToolErrorCode::ScheduleNotRunnable.into())
    );
    assert!(!output.yields_turn());
    assert!(output.text.contains("UZ-SCHED-011"), "{}", output.text);
}

#[tokio::test]
async fn an_unreachable_daemon_reads_as_unreachable() {
    let verbs = RecordingVerbs::answering(Err(Unanswered::Unreachable), Ok(true));
    let run = run_with(&verbs);

    let output = call_built(&run, "schedule", json!({"action": "list"})).await;

    assert_eq!(
        output.error_code,
        Some(ToolErrorCode::AgentsfleetdUnreachable.into())
    );
}

#[tokio::test]
async fn naming_a_fleet_refuses_the_call() {
    let (asked, output) = asked(
        "schedule",
        json!({"duration_seconds": 10, "prompt": "m", "fleet_id": "x"}),
    )
    .await;
    assert_eq!(
        output.error_code,
        Some(ToolErrorCode::InvalidArguments.into())
    );
    assert!(asked.is_empty(), "{asked:?}");
}

async fn posted(delivered: Result<bool, Unanswered>, text: &str) -> (ToolOutput, Vec<Asked>) {
    let verbs = RecordingVerbs::answering(Ok(String::new()), delivered);
    let run = run_with(&verbs);
    let output = call_built(&run, "message", json!({"text": text})).await;
    (output, verbs.asked())
}

#[tokio::test]
async fn test_message_tool_posts_or_names_gap() {
    let (output, asked) = posted(Ok(true), "fix pushed as a draft").await;
    assert_eq!(output.text, "posted to the conversation");
    assert_eq!(output.error_code, None);
    assert_eq!(asked, [Asked::Message("fix pushed as a draft".to_owned())]);

    let (output, _asked) = posted(
        Err(Unanswered::Refused(Some(
            af_core::error_code::MESSAGE_NO_CHANNEL,
        ))),
        "anyone there?",
    )
    .await;
    assert_eq!(
        output.error_code,
        Some(ToolErrorCode::MessageNoChannel.into())
    );
    assert!(output.text.contains("UZ-RUN-019"), "{}", output.text);
}

#[tokio::test]
async fn an_undelivered_line_is_a_failed_call() {
    let (output, _asked) = posted(Ok(false), "status").await;
    assert_eq!(
        output.error_code,
        Some(ToolErrorCode::UpstreamUnreachable.into())
    );
    assert!(
        output.text.ends_with("say it in the answer instead"),
        "{}",
        output.text
    );
}

#[tokio::test]
async fn the_message_tool_posts_long_and_often() {
    let verbs = RecordingVerbs::answering(Ok(String::new()), Ok(true));
    let run = run_with(&verbs);
    let long = "w".repeat(10_000);
    let mut said = vec![long.clone()];
    said.extend((2..=9).map(|line| format!("line {line}")));
    for text in &said {
        let output = call_built(&run, "message", json!({ "text": text })).await;
        assert_eq!(output.error_code, None, "{text:.20}");
        assert_eq!(output.text, "posted to the conversation");
    }
    let asked = verbs.asked();
    assert_eq!(asked.len(), 9);
    assert_eq!(
        asked,
        said.into_iter().map(Asked::Message).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn an_unnumbered_call_sends_nothing() {
    use guffbolt::CallRef;
    use guffbolt::tools::message::Channel as _;

    let verbs = RecordingVerbs::answering(Ok(ANSWER.to_owned()), Ok(true));
    let run = run_with(&verbs);
    let unnumbered = CallRef {
        step: 1,
        index: 0,
        call_id: "never-opened".to_owned(),
    };

    let posted = super::Fenced::new(&run)
        .post(&unnumbered, "hello", None)
        .await;

    assert!(posted.is_err(), "an unnumbered call is refused");
    assert!(verbs.asked().is_empty(), "{:?}", verbs.asked());
}

#[path = "fenced_subagent_tests.rs"]
mod subagent_tests;
