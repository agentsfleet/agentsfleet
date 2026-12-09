//! Late source deliveries must revoke a goal report when acknowledgement fails.
use super::*;

#[derive(Debug)]
struct LateReply {
    replies: replies_fixture::Replies,
    reads: AtomicUsize,
}

#[async_trait::async_trait]
impl RunVerbs for LateReply {
    async fn schedules(&self, _: ScheduleCall<'_>) -> Result<String, Unanswered> {
        Err(Unanswered::Unreachable)
    }
    async fn message(&self, _: u64, _: &str) -> Result<bool, Unanswered> {
        Err(Unanswered::Unreachable)
    }
    async fn durable_task_inputs(
        &self,
        query: DurableTaskInputsQuery,
    ) -> Result<DurableTaskInputsResponse<'static>, Unanswered> {
        let mut page = self.replies.durable_task_inputs(query).await?;
        // Deliver this late source only at the final answer boundary (read 6),
        // after step 1's before_model/after_group and step 2's before_model.
        if self.reads.fetch_add(1, Ordering::SeqCst) < 6 {
            page.current_interpretation = None;
        }
        Ok(page)
    }
    async fn durable_task_effects(
        &self,
        query: DurableTaskEffectsQuery,
    ) -> Result<DurableTaskEffectsPage, Unanswered> {
        self.replies.durable_task_effects(query).await
    }
    async fn durable_task_decision(
        &self,
        input: DecisionReservationInput,
    ) -> Result<DecisionEvaluation, Unanswered> {
        self.replies.durable_task_decision(input).await
    }
    async fn durable_task_input_receipt(
        &self,
        input: DurableTaskInputReceiptInput,
    ) -> Result<DurableTaskInputReceiptResult, Unanswered> {
        self.replies.durable_task_input_receipt(input).await
    }
}

#[tokio::test]
async fn late_unacknowledged_reply_revokes_goal_report_and_retains_recovery() -> crate::Result<()> {
    let mut replies = replies_fixture::source(vec![replies_fixture::item(
        ITEM,
        DurableTaskInputAction::NewWork,
        true,
    )]);
    replies.wrong_ack = true;
    let native = LateReply {
        replies,
        reads: AtomicUsize::new(0),
    };
    let tool = &afr_tools::catalog::RUN_COMMAND;
    let script = Script::new([
        vec![
            call(
                "inspect",
                tool.name(),
                serde_json::json!({"command_line":"true"}),
            ),
            ended(false),
        ],
        vec![say("done"), ended(false)],
    ]);
    let engine =
        super::super::super::tests::engine(vec![Canned::boxed(tool, "inspected")], &script);
    let this_run = assigned_run(&[tool.name()], 16_384);
    let prepared = PreparedDurableTask {
        inputs: native.replies.goals.inputs.clone(),
        execution_deadline: native.replies.goals.inputs.execution_deadline,
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    assert_late_reply_outcome(&native, &script, &output);
    Ok(())
}

fn assert_late_reply_outcome(native: &LateReply, script: &Script, output: &crate::RunOutput) {
    assert_eq!(
        output.result.outcome,
        crate::ResultOutcome::Completed(crate::Completed)
    );
    assert!(output.task.is_none());
    assert!(output.recovery.is_some());
    assert!(
        output
            .result
            .content
            .contains("input replies could not be acknowledged")
    );
    assert_eq!(
        native
            .replies
            .goals
            .requests
            .lock()
            .expect("goal calls")
            .len(),
        1
    );
    let receipts = native.replies.receipts.lock().expect("source replies");
    assert_eq!(receipts.len(), 1);
    assert!(
        receipts
            .first()
            .and_then(|receipt| receipt.response_text.as_deref())
            .is_some_and(|text| text.contains("accepted into the task")),
        "{receipts:?}"
    );
    // The queued item's answer is fixed text: no extra model call writes it.
    assert_eq!(script.sent().len(), 2);
}
