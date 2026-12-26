//! A request longer than its model reads is shortened and sent once more, and
//! the input a provider reports decides when the next one is shortened.

use std::sync::Arc;

use af_egress::testing::RecordingTransport;
use af_wire::activity::ActivityFrame;
use af_wire::context::{ContextProgress, ContextState};
use af_wire::report::FailureClass;
use afr_agent::{ResultOutcome, RunOutput};
use afr_tools::{Catalog, catalog::FILE_READ};
use serde_json::json;

use super::limits_flow::{PHYSICAL, configured_run, tool_reply, workspace};
use super::support::{Fake, Reply, Seen, engine_hosting, run_with, wires::Wire};

const WIRE: Wire = Wire::Messages;
const ANSWER: &str = "Final answer";
/// What a file read left in the conversation, until a summary replaced it.
const READ: &str = "bounded tool result";

fn too_long() -> Reply {
    Reply::Refusal {
        status: 400,
        body: json!({"type": "error", "error": {"type": "invalid_request_error",
            "message": "prompt is too long: 40000 tokens > 32768 maximum"}})
        .to_string(),
    }
}

fn notes() -> Reply {
    let notes = json!({"goal": "Read context.txt, then answer.", "constraints": [],
        "decisions": [], "completed": ["Read context.txt"], "remaining": ["answer"],
        "references": ["context.txt"]});
    WIRE.answer(&notes.to_string())
}

/// A file read whose turn the provider says read `tokens` of input.
fn read_reporting(tokens: u32) -> Reply {
    let Reply::Stream(mut events) = tool_reply(WIRE) else {
        panic!("the tool reply streams");
    };
    let start = events
        .iter_mut()
        .find(|event| event.contains("\"input_tokens\":6"))
        .unwrap();
    *start = start.replace("\"input_tokens\":6", &format!("\"input_tokens\":{tokens}"));
    Reply::Stream(events)
}

/// Runs a conversation the whole physical window is open to against `replies`.
async fn converse(replies: Vec<Reply>) -> (RunOutput, Vec<Seen>) {
    let (output, _frames, seen) = watched(replies).await;
    (output, seen)
}

/// [`converse`], with every frame the run sent.
async fn watched(replies: Vec<Reply>) -> (RunOutput, Vec<ActivityFrame<'static>>, Vec<Seen>) {
    let (_scratch, client, _text) = workspace().await;
    let mut fake = Fake::serve(replies).await;
    let mut held = configured_run(&fake, &[FILE_READ.name()], "Read context.txt, then answer.");
    held.policy.context.context_cap_tokens = PHYSICAL;
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let engine = engine_hosting(&fake, Catalog::hosted(Arc::new(transport)));
    let (output, frames) = run_with(&engine, &held, Some(&client)).await;
    (output, frames, fake.seen())
}

/// How many file reads `request` still carries.
fn reads(request: &Seen) -> usize {
    WIRE.results(&request.body)
        .iter()
        .filter(|text| text.contains(READ))
        .count()
}

/// Whether `request` asks for notes: a summary call is offered no tool.
fn is_summary(request: &Seen) -> bool {
    WIRE.offered(&request.body).is_empty()
}

fn states(frames: &[ActivityFrame<'_>]) -> Vec<ContextState> {
    frames
        .iter()
        .filter_map(|frame| match frame {
            ActivityFrame::ContextProgress(ContextProgress { state, .. }) => Some(*state),
            _ => None,
        })
        .collect()
}

// Value: protects=a chat the estimate counted short goes on;
// fails_when=the refusal ends the run, or the same request is sent again;
// seam=local HTTPS provider and real guest agent socket.
#[tokio::test]
async fn a_request_refused_for_its_length_is_summarized_and_sent_once_more() {
    let replies = vec![
        tool_reply(WIRE),
        tool_reply(WIRE),
        too_long(),
        notes(),
        WIRE.answer(ANSWER),
    ];
    let (output, seen) = converse(replies).await;

    assert_eq!(output.result.content, ANSWER, "{:?}", output.result.outcome);
    assert_eq!(seen.len(), 5);
    assert_eq!(reads(&seen[2]), 2, "the refused request");
    assert!(is_summary(&seen[3]));
    assert!(!is_summary(&seen[4]));
    assert_eq!(reads(&seen[4]), 1, "notes stand for the older read");
}

#[tokio::test]
async fn a_request_refused_again_after_its_summary_ends_the_run_as_that_refusal() {
    let replies = vec![
        tool_reply(WIRE),
        tool_reply(WIRE),
        too_long(),
        notes(),
        too_long(),
        WIRE.answer("unreachable"),
    ];
    let (output, seen) = converse(replies).await;

    let ResultOutcome::Failed(failure) = output.result.outcome else {
        panic!("a request refused twice fails the run");
    };
    assert_eq!(
        failure.detail,
        "the model provider refused the turn with status 400 (invalid_request_error)"
    );
    assert_eq!(seen.len(), 5, "sent once more, never twice");
}

// Its text already went out live; a second answer would show beside it.
#[tokio::test]
async fn a_reply_that_showed_text_before_the_refusal_is_not_asked_for_again() {
    let Reply::Stream(mut events) = WIRE.answer("Partly") else {
        panic!("an answer streams");
    };
    events.truncate(3);
    let error = json!({"type": "error", "error": {"type": "invalid_request_error",
        "message": "prompt is too long: 40000 tokens > 32768 maximum"}});
    events.push(format!("event: error\ndata: {error}\n\n"));
    let replies = vec![tool_reply(WIRE), Reply::Stream(events), notes()];
    let (output, seen) = converse(replies).await;

    let ResultOutcome::Failed(failure) = output.result.outcome else {
        panic!("a reply cut by its refusal is no answer");
    };
    assert_eq!(failure.class, Some(FailureClass::TransportLoss));
    assert_eq!(
        failure.detail,
        "the model provider ended the turn early: invalid_request_error"
    );
    assert_eq!(seen.len(), 2);
}

// Value: protects=a dense conversation is summarized before its provider
// refuses it; fails_when=the plain estimate, which still fits, decides.
#[tokio::test]
async fn the_input_a_provider_reports_brings_the_summary_forward() {
    let plain = vec![tool_reply(WIRE), tool_reply(WIRE), WIRE.answer(ANSWER)];
    let (output, seen) = converse(plain).await;
    assert_eq!(output.result.content, ANSWER);
    assert!(seen.iter().all(|request| !is_summary(request)));

    let dense = vec![
        tool_reply(WIRE),
        read_reporting(24_000),
        notes(),
        WIRE.answer(ANSWER),
    ];
    let (output, seen) = converse(dense).await;
    assert_eq!(output.result.content, ANSWER, "{:?}", output.result.outcome);
    assert_eq!(seen.len(), 4);
    assert!(is_summary(&seen[2]));
    assert_eq!(reads(&seen[3]), 1, "the newest read stays word for word");
}

// Value: protects=a summary request that is itself too long covers less and is
// sent again, and the person is never told it was interrupted.
#[tokio::test]
async fn a_summary_refused_for_its_length_covers_fewer_exchanges_the_second_time() {
    let replies = vec![
        tool_reply(WIRE),
        tool_reply(WIRE),
        read_reporting(24_000),
        too_long(),
        notes(),
        notes(),
        WIRE.answer(ANSWER),
    ];
    let (output, frames, seen) = watched(replies).await;

    assert_eq!(output.result.content, ANSWER, "{:?}", output.result.outcome);
    let summaries: Vec<usize> = seen
        .iter()
        .filter(|request| is_summary(request))
        .map(|request| request.body.to_string().matches(READ).count())
        .collect();
    assert!(
        summaries[1] < summaries[0],
        "the refused summary covered {} lines, the next {}",
        summaries[0],
        summaries[1]
    );
    assert!(
        !states(&frames).contains(&ContextState::Interrupted),
        "{:?}",
        states(&frames)
    );
}

// Value: protects=a subagent whose text is denser than it looks is shortened in
// time, and its parent's chat is not; fails_when=a loop measures by another's
// reports, or a subagent by none; seam=one engine driving a subagent's run,
// then its parent's.
#[tokio::test]
async fn a_subagent_is_shortened_by_its_own_reports_and_its_parent_is_not() {
    let (_scratch, client, _text) = workspace().await;
    let replies = vec![
        tool_reply(WIRE),
        read_reporting(24_000),
        notes(),
        WIRE.answer("Child answer"),
        tool_reply(WIRE),
        tool_reply(WIRE),
        WIRE.answer(ANSWER),
    ];
    let mut fake = Fake::serve(replies).await;
    let mut parent = configured_run(&fake, &[FILE_READ.name()], "Read context.txt, then answer.");
    parent.policy.context.context_cap_tokens = PHYSICAL;
    let mut child = parent.clone();
    child.subagent = Some(af_wire::subagent_verb::SubagentContext {
        lane_id: "019f0000-0000-7000-8000-000000000010".into(),
        parent_lane_id: "019f0000-0000-7000-8000-000000000001".into(),
        role: "Researcher".into(),
        workspace_mode: af_wire::subagent_verb::WorkspaceMode::Inherit,
        system_prompt: Some("Read the file.".into()),
        parent_checkpoint_id: None,
        share_branch: None,
    });
    let (transport, _sent) = RecordingTransport::replying(200, "");
    let engine = engine_hosting(&fake, Catalog::hosted(Arc::new(transport)));

    let (answered, _frames) = run_with(&engine, &child, Some(&client)).await;
    assert_eq!(answered.result.content, "Child answer");
    let (answered, _frames) = run_with(&engine, &parent, Some(&client)).await;
    assert_eq!(answered.result.content, ANSWER);

    let seen = fake.seen();
    let summaries: Vec<usize> = (0..seen.len())
        .filter(|&number| is_summary(&seen[number]))
        .collect();
    assert_eq!(summaries, [2], "the subagent's third request, and no other");
}
