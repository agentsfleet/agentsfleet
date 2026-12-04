//! Ordered source reply outcomes through the public root execution boundary.

#![expect(
    clippy::expect_used,
    reason = "test fixture: poisoned state must fail the test"
)]

use super::replies_fixture::*;
use super::*;

#[tokio::test]
async fn answered_items_and_inputs_not_yet_incorporated_get_no_new_reply() -> crate::Result<()> {
    let mut later = item(PENDING, DurableTaskInputAction::Steer, true);
    later.binding.input_sequence = Some(5);
    let mut queued = item(SOURCE, DurableTaskInputAction::Steer, false);
    queued.response_text = Some("Earlier answer.".to_owned());
    let native = source(vec![
        later,
        item(ITEM, DurableTaskInputAction::NewWork, true),
        queued,
    ]);
    let script = Script::new([vec![say("Work needs checks."), ended(false)]]);

    let output = execute(&script, &native).await?;

    // Both active items share the one task answer; the earlier reply stands.
    assert_eq!(
        output.result.content,
        "Work needs checks.\n\nEarlier answer."
    );
    let receipts = native.receipts.lock().expect("fixture mutex is unpoisoned");
    assert_eq!(
        receipts
            .iter()
            .map(|receipt| receipt.item_id.as_str())
            .collect::<Vec<_>>(),
        vec![ITEM],
        "the input at sequence 5 is not incorporated, and the queued item was answered"
    );
    assert_eq!(script.sent().len(), 1);
    Ok(())
}

#[test]
fn a_judged_block_replies_with_its_cause() {
    use crate::harness::durable_task::reply;
    use af_wire::decision::GoalStop;
    let blocked = DurableTaskDisposition::Blocked;
    let picked = "The goal check picked BLOCKED for this task. Tell the fleet what the task needs with `agentsfleet fleet steer`, or change what counts as done in the browser.";
    let unsure = "The goal check was not sure what this task should do next, so it stopped. Tell the fleet how to go on with `agentsfleet fleet steer`.";

    assert_eq!(reply(blocked, Some(GoalStop::Blocked), "  "), picked);
    assert_eq!(reply(blocked, Some(GoalStop::Uncertain), ""), unsure);
    assert_eq!(
        reply(
            blocked,
            Some(GoalStop::Blocked),
            "The deploy key is missing.\n"
        ),
        format!("The deploy key is missing.\n\n{picked}")
    );
    // A failed save, which names no cause, reads as it always has.
    assert_eq!(
        reply(blocked, None, ""),
        "The task is blocked; its current progress will be saved."
    );
}
