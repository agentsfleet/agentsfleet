//! An earlier turn's calls replay as its run made them, as tool steps or as
//! text, and scrubbed, so a follow-up reads what that run read.
#![expect(
    clippy::indexing_slicing,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use af_wire::run::{EarlierCall, RunPayload};
use af_wire::tool_detail::ItemStatus;
use af_wire::turn::TurnKind;
use afr_tools::catalog::{SCREENSHOT, UPDATE_PLAN};
use guffbolt::{Message, Replay};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{ANSWERED, ASKED, CURRENT, first_request, with_history};
use crate::fixture::{Canned, GITHUB_TOKEN, Script, clean, say};
use crate::harness::tests::{drive, engine};

/// One call an earlier turn's run made, as the daemon carries it.
fn earlier_call(number: u64, output: &str) -> EarlierCall<'static> {
    EarlierCall {
        call_id: format!("3:{number}").into(),
        tool: UPDATE_PLAN.name().into(),
        arguments: serde_json::Map::from_iter([("step".to_owned(), json!(number))]),
        output: output.to_owned().into(),
        status: ItemStatus::Succeeded,
    }
}

/// The first request a run offered `update_plan` sends.
async fn first_request_with_a_tool(run: &RunPayload<'_>) -> crate::fixture::Sent {
    let script = Script::new([vec![say("done")]]);
    let engine = engine(vec![Canned::boxed(&UPDATE_PLAN, "planned")], &script);
    drive(&engine, run, &CancellationToken::new()).await;
    script.sent().remove(0)
}

#[tokio::test]
async fn an_access_continuation_sends_the_tool_call_and_its_decision_to_the_model() {
    const OUTPUT: &str =
        "Waiting for a person to approve access to sentry.\n\nThe access request was approved.";
    let mut run = with_history(&[("Ask for sentry.", "")]);
    run.event.event_type = TurnKind::Continuation;
    run.event.request_json = r#"{"message":"approved","asked_turn_id":"asking"}"#.into();
    run.policy.tools = vec![UPDATE_PLAN.name().into()];
    run.history[0].calls = vec![EarlierCall {
        tool: "request_access".into(),
        arguments: serde_json::Map::from_iter([("name".to_owned(), json!("sentry"))]),
        ..earlier_call(1, OUTPUT)
    }];

    let sent = first_request_with_a_tool(&run).await;
    assert!(matches!(
        sent.messages.get(1),
        Some(Message::Assistant { calls, .. }) if calls.iter().any(|call|
            call.id == "earlier_3_1" && call.name == "request_access" && call.arguments == json!({"name": "sentry"}))
    ));
    assert_eq!(
        sent.messages.get(2),
        Some(&Message::ToolResult {
            call_id: "earlier_3_1".into(),
            output: OUTPUT.into(),
            image: None,
        })
    );
    assert_eq!(
        sent.messages.last(),
        Some(&Message::User("approved".into()))
    );
}

#[tokio::test]
async fn a_withheld_tools_earlier_call_still_replays() {
    let mut run = with_history(&[(ASKED, ANSWERED)]);
    run.policy.tools = vec![UPDATE_PLAN.name().into(), SCREENSHOT.name().into()];
    run.history[0].calls = vec![EarlierCall {
        tool: SCREENSHOT.name().into(),
        arguments: serde_json::Map::new(),
        ..earlier_call(1, "Attached a screenshot")
    }];

    let sent = first_request_with_a_tool(&run).await;

    assert_eq!(sent.tools, [UPDATE_PLAN.name()]);
    assert!(
        matches!(sent.messages.get(1), Some(Message::Assistant { calls, .. })
        if calls.len() == 1 && calls[0].name == SCREENSHOT.name())
    );
    assert_eq!(
        sent.messages.get(2),
        Some(&Message::ToolResult {
            call_id: "earlier_3_1".into(),
            output: "Attached a screenshot".into(),
            image: None,
        })
    );
}

/// An earlier turn's calls lead the conversation in the order its run made
/// them, each as the step that called it and the result it read, between
/// what was asked and what was answered, so the follow-up sees them as the
/// earlier run did.
#[tokio::test]
async fn test_earlier_calls_open_the_conversation_in_order() {
    let mut run = with_history(&[(ASKED, ANSWERED)]);
    run.policy.tools = vec![UPDATE_PLAN.name().into()];
    run.history[0].calls = vec![earlier_call(1, "plan one"), earlier_call(2, "plan two")];

    let sent = first_request_with_a_tool(&run).await;

    let step = |number: u64| Message::Assistant {
        text: String::new(),
        calls: vec![guffbolt::Call {
            id: format!("earlier_3_{number}"),
            name: UPDATE_PLAN.name().to_owned(),
            arguments: json!({ "step": number }),
        }],
        replay: Replay::default(),
    };
    let result = |number: u64, output: &str| Message::ToolResult {
        call_id: format!("earlier_3_{number}"),
        output: output.to_owned(),
        image: None,
    };
    assert_eq!(
        sent.messages,
        [
            Message::User(ASKED.to_owned()),
            step(1),
            result(1, "plan one"),
            step(2),
            result(2, "plan two"),
            Message::Assistant {
                text: ANSWERED.to_owned(),
                calls: Vec::new(),
                replay: Replay::default(),
            },
            Message::User(CURRENT.to_owned()),
        ]
    );
}

/// A secret an earlier call took or returned is scrubbed as the current
/// message's would be.
#[tokio::test]
async fn test_earlier_calls_are_scrubbed() {
    let mut run = with_history(&[(ASKED, ANSWERED)]);
    run.policy.tools = vec![UPDATE_PLAN.name().into()];
    let mut call = earlier_call(1, &format!("read {GITHUB_TOKEN}"));
    call.arguments
        .insert("token".to_owned(), json!(GITHUB_TOKEN));
    run.history[0].calls = vec![call];

    let sent = first_request_with_a_tool(&run).await;

    let rendered = format!("{:?}", sent.messages);
    assert!(!rendered.contains(GITHUB_TOKEN), "{rendered}");
    assert!(
        matches!(&sent.messages[2], Message::ToolResult { output, .. } if *output == clean(&format!("read {GITHUB_TOKEN}")).into_inner()),
        "{rendered}"
    );
}

/// A run offered no tool reads an earlier turn's calls as text ahead of the
/// answer: a provider can refuse tool blocks in a request that
/// declares no tools, and nothing the calls returned is lost.
#[tokio::test]
async fn test_a_run_offered_no_tool_reads_earlier_calls_as_text() {
    let mut run = with_history(&[(ASKED, ANSWERED)]);
    run.history[0].calls = vec![earlier_call(1, "plan one"), earlier_call(2, "")];

    let sent = first_request(&run).await;

    let tool = UPDATE_PLAN.name();
    assert_eq!(
        sent.messages,
        [
            Message::User(ASKED.to_owned()),
            Message::Assistant {
                text: format!(
                    "[Assistant tool calls]: {tool}(step=1)\n\n[Tool result]: plan one\n\n\
                     [Assistant tool calls]: {tool}(step=2)\n\n{ANSWERED}"
                ),
                calls: Vec::new(),
                replay: Replay::default(),
            },
            Message::User(CURRENT.to_owned()),
        ]
    );
}

/// A secret an earlier call took or returned is scrubbed from its text form
/// as from its tool step.
#[tokio::test]
async fn test_earlier_calls_as_text_are_scrubbed() {
    let mut run = with_history(&[(ASKED, ANSWERED)]);
    let mut call = earlier_call(1, &format!("read {GITHUB_TOKEN}"));
    call.arguments
        .insert("token".to_owned(), json!(GITHUB_TOKEN));
    run.history[0].calls = vec![call];

    let sent = first_request(&run).await;

    let rendered = format!("{:?}", sent.messages);
    assert!(!rendered.contains(GITHUB_TOKEN), "{rendered}");
    assert!(rendered.contains("[Tool result]: read "), "{rendered}");
}
