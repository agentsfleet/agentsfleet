//! Ordered source reply outcomes through the public root execution boundary.

#![expect(
    clippy::expect_used,
    reason = "test fixture: poisoned state must fail the test"
)]

use super::replies_fixture::*;
use super::*;
use af_core::test_util::trace::{Capture, CapturedEvent};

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

#[tokio::test]
async fn resuming_after_moved_head_tells_the_model_and_records_restored_checkpoint()
-> crate::Result<()> {
    use super::recovery_fixture::{execute as run_recovery, receipts};

    let first_script = Script::new([vec![say("Saved progress."), ended(false)]]);
    let first = run_recovery(&first_script, &receipts(), None).await?;
    let mut recovered = first
        .recovery
        .ok_or_else(crate::decision::unavailable)?
        .with_moved_head("d".repeat(40));
    recovered.task.checkpoint_id = Some(SOURCE.into());
    recovered.task.checkpoint_generation = Some(2);

    let script = Script::new([vec![say("Rebased on new head."), ended(false)]]);
    let output = run_recovery(&script, &receipts(), Some(&recovered)).await?;
    assert_eq!(output.result.content, "Rebased on new head.");
    let sent = script.sent();
    let first_req = sent.first().ok_or_else(crate::decision::unavailable)?;
    assert!(
        first_req.messages.iter().any(|message| matches!(
            message,
            guffbolt::Message::User { parts }
                if parts.iter().any(|part| part.as_text().is_some_and(|text| {
                    text.contains("The pull request head moved to commit")
                        && text.contains(&"d".repeat(40))
                }))
        )),
        "resumed prompt should carry moved-head note: {:?}",
        first_req.messages
    );
    Ok(())
}

/// A run whose first read of its task names a head another writer moved it
/// to: the run's output, the model calls it made and the save it skipped.
#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
async fn moved_under_a_run() -> crate::Result<(crate::RunOutput, usize, Vec<CapturedEvent>)> {
    let capture = Capture::install();
    let script = Script::new([vec![say("Never sent."), ended(false)]]);
    let engine = super::super::super::tests::engine(vec![], &script);
    let this_run = assigned_run(&[], 16_384);
    let mut native = goals([]);
    let mut prepared_inputs = native.inputs.clone();
    if let Some(current) = prepared_inputs.current_durable_task.as_mut() {
        current.target = pull_request("a", "b");
    }
    if let Some(current) = native.inputs.current_durable_task.as_mut() {
        current.target = pull_request("c", "d");
    }
    let prepared = PreparedDurableTask {
        execution_deadline: prepared_inputs.execution_deadline,
        inputs: prepared_inputs,
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    let skipped = capture
        .events()
        .into_iter()
        .filter(|event| event.field("event") == Some("task_save_skipped"))
        .collect();
    Ok((output, script.sent().len(), skipped))
}

#[tokio::test]
async fn mid_run_head_move_without_new_effect_stops_before_calling_the_model() -> crate::Result<()>
{
    let (output, sent, skipped) = moved_under_a_run().await?;
    assert!(output.task.is_none());
    assert_eq!(
        output.result.outcome,
        crate::ResultOutcome::Failed(crate::Failure {
            class: None,
            detail: "the pull request changed while the run was working on it".into(),
        })
    );
    assert_eq!(sent, 0);
    // The run's files sit on the head it started from. A save would stamp
    // them with the moved head, and the next run would restore them over it.
    assert!(
        output.recovery.is_none(),
        "a run whose head another writer moved saves nothing"
    );
    let [record] = skipped.as_slice() else {
        return Err(crate::decision::unavailable());
    };
    assert_eq!(record.field("reason"), Some("head_moved"));
    assert!(record.field("run_id").is_some(), "{record:?}");
    assert!(record.field("durable_task_id").is_some(), "{record:?}");
    Ok(())
}

/// A task whose inputs read differently once its first goal check is judged.
#[derive(Debug)]
struct AfterFirstGoal {
    inner: Goals,
    change: fn(&mut DurableTaskInputsResponse<'static>),
}

#[async_trait::async_trait]
impl RunVerbs for AfterFirstGoal {
    async fn schedules(&self, call: ScheduleCall<'_>) -> Result<String, Unanswered> {
        self.inner.schedules(call).await
    }
    async fn message(
        &self,
        call_number: u64,
        text: &str,
        channel: Option<&str>,
    ) -> Result<bool, Unanswered> {
        self.inner.message(call_number, text, channel).await
    }
    async fn durable_task_inputs(
        &self,
        query: DurableTaskInputsQuery,
    ) -> Result<DurableTaskInputsResponse<'static>, Unanswered> {
        let mut response = self.inner.durable_task_inputs(query).await?;
        let judged = self
            .inner
            .requests
            .lock()
            .expect("fixture mutex is unpoisoned")
            .len();
        if judged >= 1 {
            (self.change)(&mut response);
        }
        Ok(response)
    }
    async fn durable_task_effects(
        &self,
        query: DurableTaskEffectsQuery,
    ) -> Result<DurableTaskEffectsPage, Unanswered> {
        self.inner.durable_task_effects(query).await
    }
    async fn durable_task_decision(
        &self,
        input: DecisionReservationInput,
    ) -> Result<DecisionEvaluation, Unanswered> {
        self.inner.durable_task_decision(input).await
    }
}

#[tokio::test]
async fn slice_yield_after_assistant_message_carries_the_last_assistant_answer() -> crate::Result<()>
{
    let script = Script::new([vec![
        say("Fixed 9 of 14 lint errors; next src/api"),
        ended(false),
    ]]);
    let engine = super::super::super::tests::engine(vec![], &script);
    let this_run = assigned_run(&[], 16_384);
    let verbs = AfterFirstGoal {
        inner: goals([
            evaluation("CONTINUE", Some(1.0), 0.0),
            evaluation("CONTINUE", Some(1.0), 0.0),
        ]),
        change: |response| {
            response.execution_deadline = Some(af_core::clock::after(
                af_core::clock::now(),
                std::time::Duration::from_secs(10),
            ));
        },
    };
    let prepared = PreparedDurableTask {
        execution_deadline: verbs.inner.inputs.execution_deadline,
        inputs: verbs.inner.inputs.clone(),
    };
    let output = run(&engine, &this_run, &verbs, &prepared).await?;
    assert_eq!(
        output.result.content,
        "Fixed 9 of 14 lint errors; next src/api\n\ncontinuing"
    );
    Ok(())
}

// Value: protects=a report judged before another writer moved the head is
// dropped with the save; fails_when=the report outlives the skipped save, and
// the supervisor answers that the task is blocked; seam=the run's ending.
#[tokio::test]
async fn a_report_judged_before_the_head_moved_is_dropped_with_the_save() -> crate::Result<()> {
    let script = Script::new([vec![say("Working on it."), ended(false)]]);
    let engine = super::super::super::tests::engine(vec![], &script);
    let this_run = assigned_run(&[], 16_384);
    let mut verbs = AfterFirstGoal {
        inner: goals([evaluation("CONTINUE", Some(1.0), 0.0)]),
        change: |response| {
            if let Some(task) = response.current_durable_task.as_mut() {
                task.target = pull_request("c", "d");
            }
        },
    };
    if let Some(task) = verbs.inner.inputs.current_durable_task.as_mut() {
        task.target = pull_request("a", "b");
    }
    let prepared = PreparedDurableTask {
        execution_deadline: verbs.inner.inputs.execution_deadline,
        inputs: verbs.inner.inputs.clone(),
    };

    let output = run(&engine, &this_run, &verbs, &prepared).await?;

    let judged = verbs.inner.requests.lock().expect("goal calls").len();
    assert_eq!(judged, 1, "the first answer was judged before the move");
    assert!(output.task.is_none(), "{:?}", output.task);
    assert!(output.recovery.is_none());
    assert_eq!(script.sent().len(), 1);
    Ok(())
}
