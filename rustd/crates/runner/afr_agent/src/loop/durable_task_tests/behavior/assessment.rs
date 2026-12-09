//! How a task root's answer, action group and native input cursor decide
//! whether the root ends, and with what.

use super::*;

fn prepared(native: &Goals) -> PreparedDurableTask {
    PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    }
}

#[tokio::test]
async fn a_completed_action_group_with_no_answer_reports_the_completion_it_was_granted()
-> crate::Result<()> {
    let tool = &afr_tools::catalog::UPDATE_PLAN;
    let script = Script::new([
        vec![
            call("plan", tool.name(), serde_json::json!({})),
            ended(false),
        ],
        vec![ended(false)],
    ]);
    let engine =
        super::super::super::tests::engine(vec![Canned::boxed(tool, "Plan updated")], &script);
    let this_run = assigned_run(&[tool.name()], 16_384);
    let native = goals([evaluation("DONE", Some(1.0), 1.0)]);

    let output = run(&engine, &this_run, &native, &prepared(&native)).await?;

    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Complete);
    assert!(
        output
            .result
            .content
            .starts_with("The action group finished and the goal assessment requested completion."),
        "{}",
        output.result.content
    );
    assert_eq!(script.sent().len(), 2, "boundary answer ended the root");
    Ok(())
}

#[derive(Debug)]
struct StepBudgetVerbs {
    goals: Goals,
    reads: AtomicUsize,
    inject_input_at: Option<usize>,
    exhaust_nanos_at: Option<usize>,
}

#[async_trait::async_trait]
impl RunVerbs for StepBudgetVerbs {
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
        let after = query.after_input_sequence.unwrap_or(0);
        let read = self.reads.fetch_add(1, Ordering::SeqCst);
        let mut page = self.goals.durable_task_inputs(query).await?;
        if self.inject_input_at.is_some_and(|at| read >= at) {
            if let Some(task) = page.current_durable_task.as_mut() {
                task.input_sequence = 1;
                task.covered_input_sequence = after.min(1);
            }
            if after < 1 {
                page.accepted_inputs.push(DurableTaskAcceptedInput {
                    source_turn_id: SOURCE.to_owned(),
                    item_id: "019f0000-0000-7000-8000-000000000042".to_owned(),
                    durable_task: DecisionDurableTaskVersion {
                        durable_task_id: SOURCE.to_owned(),
                        generation: 1,
                    },
                    sequence: 1,
                    action: DurableTaskInputAction::Steer,
                    accepted_text: "Focus on module A".to_owned(),
                    interpretation: "Focus on module A".to_owned(),
                    applied: true,
                    response_text: Some("Acknowledged".to_owned()),
                });
            }
        }
        if self.exhaust_nanos_at.is_some_and(|at| read >= at)
            && let Some(task) = page.current_durable_task.as_mut()
        {
            task.limits.model_nanos = 1000;
            task.usage.model_nanos = 1000;
        }
        Ok(page)
    }
    async fn durable_task_effects(
        &self,
        query: DurableTaskEffectsQuery,
    ) -> Result<DurableTaskEffectsPage, Unanswered> {
        self.goals.durable_task_effects(query).await
    }
    async fn durable_task_decision(
        &self,
        input: DecisionReservationInput,
    ) -> Result<DecisionEvaluation, Unanswered> {
        self.goals.durable_task_decision(input).await
    }
}

#[tokio::test]
async fn test_durable_task_defers_decision_to_boundary_and_checks_max_model_nanos()
-> crate::Result<()> {
    let tool = &afr_tools::catalog::UPDATE_PLAN;
    // Part 1: 4 tool steps before answer -> 1 decision call (not 4), and input
    // arriving on step 2 is incorporated before step 3.
    let script = Script::new([
        vec![call("s1", tool.name(), serde_json::json!({})), ended(false)],
        vec![call("s2", tool.name(), serde_json::json!({})), ended(false)],
        vec![call("s3", tool.name(), serde_json::json!({})), ended(false)],
        vec![call("s4", tool.name(), serde_json::json!({})), ended(false)],
        vec![say("All 4 steps completed."), ended(false)],
    ]);
    let engine = super::super::super::tests::engine(vec![Canned::boxed(tool, "step ok")], &script);
    let this_run = assigned_run(&[tool.name()], 16_384);
    let native = StepBudgetVerbs {
        goals: goals([evaluation("DONE", Some(1.0), 1.0)]),
        reads: AtomicUsize::new(0),
        inject_input_at: Some(6),
        exhaust_nanos_at: None,
    };
    let output = run(&engine, &this_run, &native, &prepared(&native.goals)).await?;
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Complete);
    assert_eq!(
        native
            .goals
            .requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        1,
        "4 tool steps + answer must trigger exactly 1 decision call"
    );
    let sent = script.sent();
    assert_eq!(sent.len(), 5);
    assert!(
        sent.get(2).is_some_and(|req| req.messages.iter().any(|m| {
            matches!(m, guffbolt::Message::User(t) if t.contains("Focus on module A"))
        })),
        "input arriving during step 2 must be reconciled before step 3"
    );

    // Part 2: exceeding model_nanos on step 2 halts immediately between boundaries.
    let script2 = Script::new([
        vec![call("s1", tool.name(), serde_json::json!({})), ended(false)],
        vec![call("s2", tool.name(), serde_json::json!({})), ended(false)],
        vec![call("s3", tool.name(), serde_json::json!({})), ended(false)],
        vec![say("Should never reach answer."), ended(false)],
    ]);
    let engine2 =
        super::super::super::tests::engine(vec![Canned::boxed(tool, "step ok")], &script2);
    let native2 = StepBudgetVerbs {
        goals: goals([evaluation("DONE", Some(1.0), 1.0)]),
        reads: AtomicUsize::new(0),
        inject_input_at: None,
        exhaust_nanos_at: Some(6),
    };
    let output2 = run(&engine2, &this_run, &native2, &prepared(&native2.goals)).await?;
    assert!(
        output2.task.is_none(),
        "halted budget must not authorize completion"
    );
    assert_eq!(
        output2.result.outcome,
        crate::ResultOutcome::Failed(crate::Failure {
            class: None,
            detail: "the run was stopped before it finished".into(),
        })
    );
    assert_eq!(
        script2.sent().len(),
        2,
        "must halt immediately on step 2 once model_nanos is exhausted"
    );
    assert_eq!(
        native2
            .goals
            .requests
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len(),
        0,
        "halting on exhausted model_nanos must not make an extra decision call"
    );
    Ok(())
}

#[tokio::test]
async fn a_native_input_cursor_ahead_of_every_readable_page_stops_the_root_before_a_model_call()
-> crate::Result<()> {
    let script = Script::new([]);
    let engine = super::super::super::tests::engine(vec![], &script);
    let this_run = assigned_run(&[], 16_384);
    let mut native = goals([]);
    if let Some(task) = native.inputs.current_durable_task.as_mut() {
        task.input_sequence = 1;
    }

    let output = run(&engine, &this_run, &native, &prepared(&native)).await?;

    assert!(script.sent().is_empty(), "the model was called");
    assert!(output.task.is_none());
    assert_eq!(output.result.content, "");
    Ok(())
}

#[tokio::test]
async fn inputs_naming_no_current_task_are_incorporated_but_stop_the_root_before_acting()
-> crate::Result<()> {
    let script = Script::new([vec![say("Investigation recorded."), ended(false)]]);
    let engine = super::super::super::tests::engine(vec![], &script);
    let this_run = assigned_run(&[], 16_384);
    let mut native = goals([evaluation("WAIT", Some(1.0), 0.0)]);
    let prepared = prepared(&native);
    native.inputs.current_durable_task = None;

    let output = run(&engine, &this_run, &native, &prepared).await?;

    // Incorporation has no task cursor to advance; effect reconciliation
    // then has no task to read effects for, so nothing may act.
    assert!(script.sent().is_empty(), "the model was called");
    assert!(
        output.task.is_none(),
        "a task the native inputs no longer name has nothing to report"
    );
    Ok(())
}
