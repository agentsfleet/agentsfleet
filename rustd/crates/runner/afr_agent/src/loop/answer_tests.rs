//! A person's answer to a run's question reaches the model exactly once,
//! whether the answering run resumes the asking run's checkpoint or, with no
//! checkpoint saved, starts fresh on the answer as its message.
#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use af_wire::run::{CheckpointOperationId, RunPayload, Turn, TurnResume, TurnWorkspace};
use af_wire::turn::TurnKind;
use guffbolt::{Call, Message, Replay};
use tokio_util::sync::CancellationToken;

use super::tests::{drive, engine};
use crate::engine::{AgentEngine as _, AgentRun, Meter, RootRecovery};
use crate::fixture::{Frames, Script, payload, say, unbounded};
use crate::testing::Discard;
use crate::{TurnRecovery, TurnSnapshot};

const ANSWER: &str = "Denied: keep the release branch";
const ASKING_CALL: &str = "ask-1";

fn id(number: u32) -> CheckpointOperationId {
    CheckpointOperationId(format!("019f0000-0000-7000-8000-{number:012x}"))
}

/// A continuation turn carrying `ANSWER` to the question turn `id(3)` asked.
fn answering() -> RunPayload<'static> {
    let mut run = payload(&[], unbounded());
    run.event.workspace_id = id(1).0.into();
    run.event.fleet_id = id(2).0.into();
    run.event.turn_id = id(4).0.into();
    run.run_id = id(5).0.into();
    run.event.event_type = TurnKind::Continuation;
    run.event.request_json = serde_json::json!({ "message": ANSWER, "asked_turn_id": id(3).0 })
        .to_string()
        .into();
    run
}

/// The asking run's checkpoint: it asked through `ASKING_CALL` and waits on it.
fn asked(run: &mut RunPayload<'_>) -> TurnRecovery {
    let call = Call {
        id: ASKING_CALL.to_owned(),
        name: "ask".to_owned(),
        arguments: serde_json::json!({ "question": "Delete the release branch?" }),
    };
    let driver = serde_json::json!({
        "answers": [], "completed_steps": 1,
        "waiting": { "call_id": ASKING_CALL, "question": "Delete the release branch?" }
    });
    saved(run, String::new(), vec![call], driver)
}

/// A checkpoint of a run that asked in plain words and waits on no call.
fn asked_in_words(run: &mut RunPayload<'_>) -> TurnRecovery {
    let driver = serde_json::json!({ "answers": [], "completed_steps": 1 });
    saved(
        run,
        "Delete the release branch?".to_owned(),
        Vec::new(),
        driver,
    )
}

/// A checkpoint from before the run asked, ending on an earlier call's result.
fn asked_after(run: &mut RunPayload<'_>) -> TurnRecovery {
    let call = Call {
        id: "list-1".to_owned(),
        name: "list".to_owned(),
        arguments: serde_json::json!({}),
    };
    let driver = serde_json::json!({ "answers": [], "completed_steps": 1 });
    let messages = vec![
        said(String::new(), vec![call]),
        Message::tool_result("list-1", "release, main"),
    ];
    saved_over(run, messages, driver)
}

/// What the model said and called in one step.
fn said(text: String, calls: Vec<Call>) -> Message {
    Message::Assistant {
        text,
        calls,
        replay: Replay::default(),
    }
}

/// A checkpoint whose history ends on the model's `text` and `calls`.
fn saved(
    run: &mut RunPayload<'_>,
    text: String,
    calls: Vec<Call>,
    driver: serde_json::Value,
) -> TurnRecovery {
    saved_over(run, vec![said(text, calls)], driver)
}

/// A checkpoint whose history is the person's request, then `messages`.
fn saved_over(
    run: &mut RunPayload<'_>,
    messages: Vec<Message>,
    driver: serde_json::Value,
) -> TurnRecovery {
    let mut history = vec![Message::user("Clean up the merged branches")];
    history.extend(messages);
    let root = RootRecovery {
        messages: history,
        driver: serde_json::from_value(driver).unwrap(),
        pinned: 1,
        ..RootRecovery::default()
    };
    let snapshot = TurnSnapshot::capture(run, TurnWorkspace::ApiOnly, None, root).unwrap();
    let descriptor = TurnResume {
        checkpoint_id: id(6),
        generation: 1,
        format_version: af_wire::run::TURN_CHECKPOINT_FORMAT,
        scope: snapshot.scope,
        manifest_root: af_core::etag::sha256_hex(b"manifest"),
        history_digest: af_core::etag::sha256_hex(&snapshot.history),
    };
    run.turn_resume = Some(descriptor.clone());
    TurnRecovery {
        descriptor,
        history: snapshot.history,
        adopted: snapshot.folds,
        workspace: TurnWorkspace::ApiOnly,
    }
}

/// The messages of the first request the model was sent, and how many
/// times the answer appears in them.
fn first_messages(script: &Script) -> (Vec<Message>, usize) {
    let sent = script.sent();
    let messages = sent.first().unwrap().messages.clone();
    let count = format!("{messages:?}").matches(ANSWER).count();
    (messages, count)
}

// Value: an answer whose asking run saved no checkpoint opens the fresh run
// once, as the person's message, and is neither lost nor repeated.
#[tokio::test]
async fn a_fresh_answering_run_sends_the_answer_once_as_its_message() {
    let script = Script::new([vec![say("kept")]]);
    let engine = engine(vec![], &script);

    let (_output, _frames) = drive(&engine, &answering(), &CancellationToken::new()).await;

    let (messages, count) = first_messages(&script);
    assert_eq!(count, 1, "{messages:?}");
    assert_eq!(messages.last(), Some(&Message::user(ANSWER)));
}

/// Both decisions reach the model beside the original instructions even when no checkpoint exists.
#[tokio::test]
async fn a_checkpoint_free_credential_decision_keeps_the_persons_request() {
    let request = "Ask for Sentry. Reply HELD 52 if approved or SKIPPED 52 if denied.";
    let waiting = "Waiting for access to Sentry.";
    for decision in ["approved", "denied"] {
        let mut run = answering();
        run.event.request_json = serde_json::json!({"asked_turn_id": id(3).0, "message": decision})
            .to_string()
            .into();
        run.history.push(Turn {
            sequence: 1,
            actor: "steer:person".into(),
            event_type: Some(TurnKind::Chat),
            message: request.into(),
            uploads: Vec::new(),
            calls: Vec::new(),
            answer: waiting.into(),
            task: None,
        });
        let script = Script::new([vec![say("acknowledged")]]);
        let (_output, _frames) =
            drive(&engine(vec![], &script), &run, &CancellationToken::new()).await;
        let (messages, _) = first_messages(&script);
        assert_eq!(
            messages,
            vec![
                Message::user(request),
                Message::Assistant {
                    text: waiting.to_owned(),
                    calls: Vec::new(),
                    replay: Replay::default()
                },
                Message::user(decision),
            ]
        );
    }
}

// Value: an answer that resumes the asking run's checkpoint is the asking
// call's result, once, and is not repeated as a message of its own.
#[tokio::test]
async fn a_resumed_answering_run_sends_the_answer_once_as_the_asking_calls_result() {
    let mut run = answering();
    let recovered = asked(&mut run);
    let (messages, count) = resumed(&run, &recovered).await;
    assert_eq!(count, 1, "{messages:?}");
    assert_eq!(
        messages.last(),
        Some(&Message::tool_result(ASKING_CALL, ANSWER))
    );
}

// Value: an answer that resumes a checkpoint with no question waiting is the
// person's next message, once; fails_when=it is dropped because no call
// awaits it; seam=the restored root's opening.
#[tokio::test]
async fn a_resumed_run_with_no_question_waiting_reads_the_answer_as_a_message() {
    let mut run = answering();
    let recovered = asked_in_words(&mut run);
    let (messages, count) = resumed(&run, &recovered).await;
    assert_eq!(count, 1, "{messages:?}");
    assert_eq!(messages.last(), Some(&Message::user(ANSWER)));
}

/// The run asked after its last save, so the save shows no question. The model
/// is told that, and never reads a bare reply as leave to act.
#[tokio::test]
async fn a_reply_whose_question_was_never_saved_says_the_question_is_missing() {
    let mut run = answering();
    let recovered = asked_after(&mut run);

    let (messages, count) = resumed(&run, &recovered).await;

    assert_eq!(count, 1, "{messages:?}");
    assert_eq!(
        messages.last(),
        Some(&Message::user(format!(
            "This is the person's reply to a question you asked, but the question was not saved. \
             If the reply is not clear by itself, ask again before you act on it. Their reply: \
             {ANSWER}"
        )))
    );
}

/// The first request a run resuming `recovered` sent, and how many times the
/// answer appears in it.
async fn resumed(run: &RunPayload<'_>, recovered: &TurnRecovery) -> (Vec<Message>, usize) {
    let script = Script::new([vec![say("kept")]]);
    let engine = engine(vec![], &script);
    let frames = Frames::default();
    let events = frames.sink();
    let stop = CancellationToken::new();

    engine
        .run(AgentRun {
            uploads: &[],
            browser: None,
            recovery: None,
            recovered_durable_task: None,
            recovered_turn: Some(recovered),
            prepared_durable_task: None,
            run,
            memory: afr_memory::Seed::default(),
            agent: &afr_guest_client::AgentSlot::unavailable(
                afr_guest_client::Unavailable::NoSandbox,
            ),
            mint: &af_egress::testing::CountingMint::never(),
            verbs: &afr_tools::CLOSED,
            checkpoint: &Discard,
            inbox: &crate::testing::NoInbox,
            events: &events,
            meter: &Meter::default(),
            stop: &stop,
        })
        .await
        .unwrap();
    drop(frames.taken());
    first_messages(&script)
}
