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
    async fn message(&self, _: u64, _: &str, _: Option<&str>) -> Result<bool, Unanswered> {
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
        crate::ResultOutcome::Failed(crate::Failure {
            class: None,
            detail: "the run could not confirm that it had read the latest message to the task"
                .into(),
        })
    );
    assert!(output.task.is_none());
    assert!(output.recovery.is_some());
    assert!(output.result.content.is_empty());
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

#[derive(Debug)]
struct FailInputsOnCall {
    replies: replies_fixture::Replies,
    fail_on: usize,
    reads: AtomicUsize,
}

#[async_trait::async_trait]
impl RunVerbs for FailInputsOnCall {
    async fn schedules(&self, _: ScheduleCall<'_>) -> Result<String, Unanswered> {
        Err(Unanswered::Unreachable)
    }
    async fn message(&self, _: u64, _: &str, _: Option<&str>) -> Result<bool, Unanswered> {
        Err(Unanswered::Unreachable)
    }
    async fn durable_task_inputs(
        &self,
        query: DurableTaskInputsQuery,
    ) -> Result<DurableTaskInputsResponse<'static>, Unanswered> {
        if self.reads.fetch_add(1, Ordering::SeqCst) == self.fail_on {
            return Err(Unanswered::Unreachable);
        }
        self.replies.durable_task_inputs(query).await
    }
    async fn durable_task_effects(
        &self,
        query: DurableTaskEffectsQuery,
    ) -> Result<DurableTaskEffectsPage, Unanswered> {
        self.replies.durable_task_effects(query).await
    }
}

#[tokio::test]
async fn input_read_failure_at_answer_or_group_boundary_stops_the_run() -> crate::Result<()> {
    // 1) Fail on on_answer (read 1: read 0 is before_model on step 1, read 1 is on_answer).
    let native_answer = FailInputsOnCall {
        replies: replies_fixture::source(vec![]),
        fail_on: 1,
        reads: AtomicUsize::new(0),
    };
    let script_answer = Script::new([vec![say("done"), ended(false)]]);
    let engine_answer = super::super::super::tests::engine(vec![], &script_answer);
    let this_run = assigned_run(&[], 16_384);
    let prepared = PreparedDurableTask {
        inputs: native_answer.replies.goals.inputs.clone(),
        execution_deadline: native_answer.replies.goals.inputs.execution_deadline,
    };
    let out_answer = run(&engine_answer, &this_run, &native_answer, &prepared).await?;
    let unread = crate::ResultOutcome::Failed(crate::Failure {
        class: None,
        detail: "the task's new input or saved changes could not be read".into(),
    });
    assert_eq!(out_answer.result.outcome, unread);

    // 2) Fail on after_group (read 0 is before_model, read 1 is after_group after tool call).
    let tool = &afr_tools::catalog::RUN_COMMAND;
    let native_group = FailInputsOnCall {
        replies: replies_fixture::source(vec![]),
        fail_on: 1,
        reads: AtomicUsize::new(0),
    };
    let script_group = Script::new([vec![
        call(
            "c1",
            tool.name(),
            serde_json::json!({"command_line": "true"}),
        ),
        ended(false),
    ]]);
    let engine_group =
        super::super::super::tests::engine(vec![Canned::boxed(tool, "ok")], &script_group);
    let tool_run = assigned_run(&[tool.name()], 16_384);
    let out_group = run(&engine_group, &tool_run, &native_group, &prepared).await?;
    assert_eq!(out_group.result.outcome, unread);
    Ok(())
}
