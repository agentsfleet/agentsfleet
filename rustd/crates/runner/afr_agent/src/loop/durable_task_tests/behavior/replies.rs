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

// Value: protects=a slice that ends on a stop replies with the stop's cause
// alone; fails_when=the slice's own prompt to the model reaches the person,
// or the cause is dropped; seam=the root loop's slice-end goal check.
#[tokio::test]
async fn a_slice_ending_on_a_stop_replies_with_its_cause_alone() -> crate::Result<()> {
    use super::goal_fixture::{PRODUCTION_CONTINUE, picked};
    for (check, cause) in [
        (
            picked("BLOCKED", 0.95, 0.95, 0.0),
            "The goal check judged this task blocked, or done while a statement is unmet. Tell the fleet what the task needs with `agentsfleet fleet steer`, or change what counts as done in the browser.",
        ),
        (
            picked("CONTINUE", 0.78, 0.71, 0.0),
            "The goal check was not sure what this task should do next, so it stopped. Tell the fleet how to go on with `agentsfleet fleet steer`.",
        ),
    ] {
        let script = Script::new([]);
        let engine = super::super::super::tests::engine(vec![], &script);
        let mut this_run = assigned_run(&[], 16_384);
        if let Some(assignment) = this_run.decision.as_mut() {
            assignment.goal.continue_action = PRODUCTION_CONTINUE;
        }
        let mut native = goals(vec![check]);
        native.inputs.execution_deadline = Some(af_core::clock::after(
            af_core::clock::now(),
            std::time::Duration::from_secs(150),
        ));
        let prepared = PreparedDurableTask {
            execution_deadline: native.inputs.execution_deadline,
            inputs: native.inputs.clone(),
        };
        let output = run(&engine, &this_run, &native, &prepared).await?;
        let report = output.task.ok_or_else(crate::decision::unavailable)?;
        assert_eq!(report.disposition, DurableTaskDisposition::Blocked);
        assert_eq!(output.result.content, cause);
        assert!(script.sent().is_empty(), "the slice ran no group");
    }
    Ok(())
}

// Value: protects=no reply tells a person a recovery reconciled; fails_when=a
// goal result with no answer replies with recovery's words; seam=the reply a
// run ending on its goal check gives.
#[test]
fn no_reply_says_recovery_reconciled() {
    for next in [
        GoalNext::Complete,
        GoalNext::Waiting,
        GoalNext::Continue,
        GoalNext::Stopped(GoalStop::Blocked),
        GoalNext::Stopped(GoalStop::Uncertain),
    ] {
        let reply = super::super::super::durable_task::reply(next, "");
        assert!(!reply.is_empty(), "{next:?}");
        assert!(!reply.contains("Recovery reconciled"), "{next:?}: {reply}");
    }
}

// Dimension 7.1 — a run at its time limit replies with its last answer and
// "continuing" (never "remains in progress"), or "continuing" alone when empty.
#[test]
fn a_run_at_its_time_limit_replies_with_its_last_answer() {
    let answer = "Fixed 9 of 14 lint errors; next src/api";
    let with_answer = super::super::super::durable_task::reply(GoalNext::Continue, answer);
    assert!(with_answer.contains(answer), "{with_answer}");
    assert!(with_answer.contains("continuing"), "{with_answer}");
    assert!(
        !with_answer.contains("remains in progress"),
        "{with_answer}"
    );

    let empty = super::super::super::durable_task::reply(GoalNext::Continue, "");
    assert_eq!(empty, "continuing");
}
