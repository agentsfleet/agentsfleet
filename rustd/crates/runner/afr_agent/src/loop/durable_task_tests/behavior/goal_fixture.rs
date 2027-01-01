//! Goal checks a test scripts answer by answer, and the run they judge.

#![expect(
    clippy::expect_used,
    reason = "test fixture: poisoned state must fail the test"
)]

use super::*;

/// The record `evaluation`, built by [`evaluation`], always carries.
pub(super) fn recorded(evaluation: &mut DecisionEvaluation) -> &mut DecisionRecorded {
    evaluation
        .recorded
        .as_deref_mut()
        .expect("the fixture's evaluation is recorded")
}

/// A goal check whose next action picks `choice` at `confidence`, with
/// probabilities `[done, wait, continue]`, and whose one statement scores
/// `statement`.
fn judged(
    choice: &str,
    [done, wait, go]: [f64; 3],
    confidence: f64,
    statement: f64,
) -> DecisionEvaluation {
    let mut judged = evaluation(choice, Some(confidence), statement);
    recorded(&mut judged).result.result = DecisionOutcome::Answered {
        answers: BTreeMap::from([
            (
                "next_action".to_owned(),
                DecisionAnswer::Choice {
                    choice: choice.to_owned(),
                    confidence: Some(confidence),
                    probabilities: [("DONE", done), ("WAIT", wait), ("CONTINUE", go)]
                        .into_iter()
                        .map(|(option, share)| (option.to_owned(), share))
                        .collect(),
                },
            ),
            (
                "verified".to_owned(),
                DecisionAnswer::Noul { noul: statement },
            ),
        ]),
    };
    judged
}

#[tokio::test]
async fn statements_that_hold_complete_the_task_whatever_the_next_action_says() -> crate::Result<()>
{
    // A task's checks: one below the bar continues, then its statement holds
    // at 0.97 while DONE has probability 0.43 and confidence 0.24. A held
    // statement also outranks a CONTINUE that clears its own threshold.
    let dev = vec![
        judged("CONTINUE", [0.015, 0.015, 0.97], 0.96, 0.26),
        judged("DONE", [0.43, 0.285, 0.285], 0.24, 0.97),
    ];
    let cleared = judged("CONTINUE", [0.0, 0.0, 1.0], 1.0, 0.97);
    for checks in [dev, vec![cleared]] {
        let groups = checks.len();
        let script = Script::new((0..groups).map(|_| vec![say("Recalled three."), ended(false)]));
        let engine = super::super::super::tests::engine(vec![], &script);
        let this_run = assigned_run(&[], 16_384);
        let native = goals(checks);
        let prepared = PreparedDurableTask {
            execution_deadline: native.inputs.execution_deadline,
            inputs: native.inputs.clone(),
        };
        let output = run(&engine, &this_run, &native, &prepared).await?;
        let report = output.task.ok_or_else(crate::decision::unavailable)?;
        assert_eq!(report.disposition, DurableTaskDisposition::Complete);
        assert_eq!(output.result.content, "Recalled three.");
        assert_eq!(script.sent().len(), groups, "each earlier check continued");
        let requests = native.requests.lock().expect("fixture mutex is unpoisoned");
        assert_eq!(requests.len(), groups);
        assert_eq!(
            report.decision_call_id.as_deref(),
            requests.last().map(|request| request.operation_id.as_str())
        );
    }
    Ok(())
}

#[tokio::test]
async fn repeated_identical_unmet_checks_escalate_to_blocked_without_decision_receipt()
-> crate::Result<()> {
    let capture = af_core::test_util::trace::Capture::install();
    let checks = vec![
        judged("CONTINUE", [0.02, 0.02, 0.96], 0.95, 0.03),
        judged("CONTINUE", [0.02, 0.02, 0.96], 0.95, 0.03),
        judged("DONE", [0.9, 0.05, 0.05], 0.95, 0.99),
    ];
    let script = Script::new((0..checks.len()).map(|_| vec![say("Same output."), ended(false)]));
    let engine = super::super::super::tests::engine(vec![], &script);
    let this_run = assigned_run(&[], 16_384);
    let native = goals(checks);
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Blocked);
    assert_eq!(report.decision_call_id, None);
    assert!(output.result.content.contains("Unmet statements: verified"));
    assert_eq!(script.sent().len(), 2);
    let events = capture.events();
    assert!(
        events
            .iter()
            .any(|ev| ev.field("event") == Some("task_goal_no_progress_escalated")),
        "expected task_goal_no_progress_escalated in {events:?}"
    );
    Ok(())
}

// Value: protects=varying read-only tool checks cannot bypass DT12 escalation
// when the same unmet statements persist; fails_when=a different tool call on
// step 2 resets the repeat counter and keeps spinning; seam=root loop unmet
// streak across distinct tool groups.
#[tokio::test]
async fn varying_tool_checks_with_same_unmet_statements_escalate_at_two() -> crate::Result<()> {
    let tool = &afr_tools::catalog::UPDATE_PLAN;
    let checks = vec![
        judged("CONTINUE", [0.02, 0.02, 0.96], 0.95, 0.35),
        judged("CONTINUE", [0.02, 0.02, 0.96], 0.95, 0.42),
        judged("DONE", [0.9, 0.05, 0.05], 0.95, 0.99),
    ];
    let script = Script::new([
        vec![
            call("c1", tool.name(), serde_json::json!({"step": 1})),
            ended(false),
        ],
        vec![say("Checked step 1."), ended(false)],
        vec![
            call("c2", tool.name(), serde_json::json!({"step": 2})),
            ended(false),
        ],
        vec![say("Checked step 2."), ended(false)],
        vec![say("Should not run."), ended(false)],
    ]);
    let engine = super::super::super::tests::engine(vec![Canned::boxed(tool, "ok")], &script);
    let this_run = assigned_run(&[tool.name()], 16_384);
    let native = goals(checks);
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Blocked);
    assert_eq!(report.decision_call_id, None);
    assert!(output.result.content.contains("Unmet statements: verified"));
    assert_eq!(script.sent().len(), 4);
    Ok(())
}

#[test]
fn unmet_streak_escalates_on_second_repeat_and_resets_on_change() {
    use super::super::super::durable_task::{
        GOAL_NO_PROGRESS, UNMET_GOAL_REPEAT_LIMIT, UnmetStreak, no_progress_reply,
    };

    let mut streak = UnmetStreak::default();
    assert_eq!(UNMET_GOAL_REPEAT_LIMIT, 2);
    assert!(!streak.record_unmet(vec!["file_created".to_owned()]));
    assert!(streak.record_unmet(vec!["file_created".to_owned()]));

    streak.reset();
    assert!(!streak.record_unmet(vec!["stmt-1".to_owned(), "stmt-2".to_owned()]));
    assert!(!streak.record_unmet(vec!["stmt-2".to_owned()]));
    assert!(streak.record_unmet(vec!["stmt-2".to_owned()]));

    assert!(!streak.record_unmet(Vec::new()));

    let msg = no_progress_reply("Checked again.", &["file_created".to_owned()]);
    assert!(msg.contains("Checked again."));
    assert!(msg.contains(GOAL_NO_PROGRESS));
    assert!(msg.contains("Unmet statements: file_created"));
    assert_eq!(no_progress_reply("", &[]), GOAL_NO_PROGRESS);
}

/// A goal check whose next action picks `choice` with probability
/// `probability` at `confidence`, the rest shared by the other options, and
/// whose one statement scores `statement`.
pub(super) fn picked(
    choice: &str,
    probability: f64,
    confidence: f64,
    statement: f64,
) -> DecisionEvaluation {
    let mut probabilities: BTreeMap<String, f64> = ["CONTINUE", "WAIT", "DONE", "BLOCKED"]
        .into_iter()
        .map(|option| (option.to_owned(), (1.0 - probability) / 3.0))
        .collect();
    probabilities.insert(choice.to_owned(), probability);
    let mut picked = evaluation(choice, Some(confidence), statement);
    recorded(&mut picked).result.result = DecisionOutcome::Answered {
        answers: BTreeMap::from([
            (
                "next_action".to_owned(),
                DecisionAnswer::Choice {
                    choice: choice.to_owned(),
                    confidence: Some(confidence),
                    probabilities,
                },
            ),
            (
                "verified".to_owned(),
                DecisionAnswer::Noul { noul: statement },
            ),
        ]),
    };
    picked
}

/// The run `checks` answer, one action group per check, under the fixture's
/// thresholds or, when given, a `continue_action` of `threshold`.
pub(super) async fn judged_run(
    checks: Vec<DecisionEvaluation>,
    threshold: Option<DecisionThreshold>,
) -> crate::Result<(crate::RunOutput, Vec<DecisionReservationInput>, usize)> {
    let groups = checks.len();
    let script =
        Script::new((0..groups).map(|_| vec![say("I need the deploy key."), ended(false)]));
    let engine = super::super::super::tests::engine(vec![], &script);
    let mut this_run = assigned_run(&[], 16_384);
    if let (Some(threshold), Some(assignment)) = (threshold, this_run.decision.as_mut()) {
        assignment.goal.continue_action = threshold;
    }
    let native = goals(checks);
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    let requests = native
        .requests
        .lock()
        .expect("fixture mutex is unpoisoned")
        .clone();
    Ok((output, requests, script.sent().len()))
}

/// The production profile's `continue_action`: probability 0.80, confidence 0.70.
pub(super) const PRODUCTION_CONTINUE: DecisionThreshold = DecisionThreshold {
    probability_bps: 8_000,
    confidence_bps: 7_000,
};
