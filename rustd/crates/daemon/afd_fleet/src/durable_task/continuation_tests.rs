//! A continuation carries no reply destination: the chat run started by a task
//! stop report owes the delivery (`M265_001` §5).

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking on a malformed fixture identifier"
)]

use af_core::id::Uuid7;
use afd_turns::Reply;

use super::Continuation;
use crate::durable_task::DurableTaskScope;

const TASK: &str = "01924f4e-0000-7000-8000-0000000000a1";
const OBJECTIVE: &str = "Fix the failing check on https://github.com/example/linkwarden/pull/11.";

fn id(text: &str) -> Uuid7 {
    Uuid7::parse(text).expect("fixture identifier")
}

fn continuation() -> Continuation {
    let scope = DurableTaskScope {
        workspace_id: id("01924f4e-0000-7000-8000-000000000001"),
        fleet_id: id("01924f4e-0000-7000-8000-00000000fee7"),
    };
    Continuation::new(&scope, &id(TASK), 4, OBJECTIVE)
}

#[test]
fn a_continuation_carries_no_reply_destination() {
    let continuation = continuation();
    let turn = continuation.turn();

    assert_eq!(turn.reply, Reply::None);
    assert_eq!(
        turn.actor,
        "durable_task:01924f4e-0000-7000-8000-0000000000a1"
    );
}

/// A continuation turn carries words for the model in `message`, read the way
/// a chat turn's message is, beside the payload naming its task and generation.
#[test]
fn a_continuation_turn_asks_the_model_to_continue_its_objective() {
    let continuation = continuation();
    let turn = continuation.turn();
    let body: serde_json::Value = serde_json::from_str(turn.request_json).expect("a JSON body");

    assert_eq!(af_wire::turn::message_of(turn.request_json), OBJECTIVE);
    assert_eq!(
        body.get("kind"),
        Some(&serde_json::json!("durable_task_continuation"))
    );
    assert_eq!(body.get("durable_task_id"), Some(&serde_json::json!(TASK)));
    assert_eq!(body.get("generation"), Some(&serde_json::json!(4)));
}
