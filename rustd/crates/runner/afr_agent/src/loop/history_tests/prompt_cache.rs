//! A follow-up repeats the earlier request's bytes, and every request files
//! the provider's prompt cache under the fleet, so the cache serves the prefix.
#![expect(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use af_wire::turn::TurnKind;
use afr_tools::catalog::{TASK_INPUT, TASK_START};
use guffbolt::Message;
use guffbolt::agents::{SPAWN_AGENT, WAIT_AGENT};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use super::{ANSWERED, ASKED, CURRENT, first_request, with_history};
use crate::fixture::{Canned, Script, call, payload, say, unbounded};
use crate::harness::tests::{drive, engine};

/// The task the root hands a child, which opens the child's conversation.
const DELEGATED: &str = "read the build log";

#[tokio::test]
async fn an_earlier_webhook_turn_renders_the_same_bytes_next_run() {
    let mut delivered = with_history(&[]);
    delivered.event.event_type = TurnKind::Webhook;
    delivered.event.actor = "webhook:fixture".into();
    let first = first_request(&delivered).await;

    let mut follow_up = with_history(&[(CURRENT, ANSWERED)]);
    follow_up.history[0].actor = "webhook:fixture".into();
    follow_up.history[0].event_type = Some(TurnKind::Webhook);
    let next = first_request(&follow_up).await;
    assert_eq!(next.messages.first(), first.messages.first());
    assert_eq!(
        next.messages.last(),
        Some(&Message::User(CURRENT.to_owned()))
    );
}

#[tokio::test]
async fn a_judged_follow_up_repeats_the_first_runs_prefix() {
    let mut requests = Vec::new();
    for (turn_id, message, history) in [
        ("first", ASKED, with_history(&[])),
        ("follow-up", CURRENT, with_history(&[(ASKED, ANSWERED)])),
    ] {
        let mut run = history;
        run.event.turn_id = turn_id.into();
        run.event.request_json = json!({"message": message}).to_string().into();
        run.policy.tools = vec![TASK_START.name().into(), TASK_INPUT.name().into()];
        run.decision = Some(Box::new(crate::fixture::decision_assignment()));
        let script = Script::new([vec![say("done")]]);
        let engine = engine(
            vec![
                Canned::boxed(&TASK_START, "unused"),
                Canned::boxed(&TASK_INPUT, "unused"),
            ],
            &script,
        );
        drive(&engine, &run, &CancellationToken::new()).await;
        requests.push(script.sent().remove(0));
    }
    let [first, follow_up] = requests.as_slice() else {
        unreachable!("two runs");
    };
    assert!(first.instructions.contains("## Durable tasks"));
    assert_eq!(first.instructions, follow_up.instructions);
    assert_eq!(first.tools, ["task_start", "task_input"]);
    assert_eq!(first.tools, follow_up.tools);
    assert_eq!(first.cache_key, follow_up.cache_key);
    assert!(follow_up.messages.starts_with(&first.messages));
}

/// A turn's cache reads and writes ride its `chat` span beside the whole
/// prompt, so a trace shows what a follow-up's repeated prefix cost.
#[tokio::test]
async fn test_cache_tokens_recorded_on_the_chat_span() {
    use af_core::test_util::trace::Capture;
    use af_observability::semconv::{
        ATTR_USAGE_CACHE_CREATION_TOKENS, ATTR_USAGE_CACHE_READ_TOKENS, ATTR_USAGE_INPUT_TOKENS,
        ATTR_USAGE_OUTPUT_TOKENS, OPERATION_CHAT,
    };

    let capture = Capture::install();
    let script = Script::new([vec![
        say("done"),
        crate::fixture::spent_caching(10, 40, 6, 2),
    ]]);
    let engine = engine(Vec::new(), &script);
    drive(
        &engine,
        &with_history(&[(ASKED, ANSWERED)]),
        &CancellationToken::new(),
    )
    .await;

    let chat = capture
        .spans()
        .into_iter()
        .find(|span| span.name == OPERATION_CHAT)
        .unwrap();
    assert_eq!(
        chat.field(ATTR_USAGE_INPUT_TOKENS),
        Some("56"),
        "fresh, read and written together"
    );
    assert_eq!(chat.field(ATTR_USAGE_OUTPUT_TOKENS), Some("2"));
    assert_eq!(chat.field(ATTR_USAGE_CACHE_READ_TOKENS), Some("40"));
    assert_eq!(chat.field(ATTR_USAGE_CACHE_CREATION_TOKENS), Some("6"));
}

/// Every request of a run files the provider's prompt cache under the
/// run's fleet, a spawned child's as well as the root's, so a follow-up and
/// every child of the fleet read the one cache.
#[tokio::test]
async fn test_every_request_keys_the_cache_by_the_fleet() {
    let script = Script::new([
        vec![call(
            "p1",
            SPAWN_AGENT,
            json!({"message": DELEGATED, "fork_turns": "none"}),
        )],
        vec![call("p2", WAIT_AGENT, json!({"target": 1}))],
        vec![say("done")],
    ])
    .with_child(DELEGATED, [vec![say("read")]]);
    let engine = engine(Vec::new(), &script);
    let run = payload(&[SPAWN_AGENT, WAIT_AGENT], unbounded());

    drive(&engine, &run, &CancellationToken::new()).await;

    let sent = script.sent();
    let kickoff = format!("{}\n{DELEGATED}", guffbolt::HARNESS_TAG);
    let child = sent.iter().filter(
        |request| matches!(request.messages.first(), Some(Message::User(text)) if text == &kickoff),
    );
    assert_eq!(
        (sent.len(), child.count()),
        (4, 1),
        "three root turns and the child's one"
    );
    for request in &sent {
        assert_eq!(request.cache_key, run.event.fleet_id, "{request:?}");
    }
}

/// A follow-up's first request repeats the previous run's, through that
/// run's message: the same system prompt, the same tools, and the earlier
/// message as it was sent, so the provider's cache can serve it.
#[tokio::test]
async fn test_history_prefix_is_byte_identical_across_runs() {
    let first = first_request(&with_history(&[])).await;
    let mut follow_up = with_history(&[(CURRENT, ANSWERED)]);
    follow_up.event.request_json = r#"{"message":"fix the second one"}"#.into();
    let second = first_request(&follow_up).await;

    assert_eq!(second.instructions, first.instructions);
    assert_eq!(second.tools, first.tools);
    assert_eq!(
        second.messages[..first.messages.len()],
        first.messages[..],
        "the earlier request is the follow-up's prefix"
    );
}
