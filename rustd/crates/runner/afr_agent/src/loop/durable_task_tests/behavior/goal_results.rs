//! Which goal results authorize a task report: held statements complete the
//! task whatever the next action says, a judged stop reports `Blocked` with
//! its call, and an untrusted record or an unusable answer reports nothing.

use super::*;
use af_core::test_util::trace::Capture;

/// The record `evaluation`, built by [`evaluation`], always carries.
fn recorded(evaluation: &mut DecisionEvaluation) -> &mut DecisionRecorded {
    evaluation
        .recorded
        .as_deref_mut()
        .expect("the fixture's evaluation is recorded")
}

/// Results that authorize no report: an answer the goal rule cannot read, and
/// a record nobody may trust, even with every statement held.
fn refused_goals() -> Vec<DecisionEvaluation> {
    let mut stale = evaluation("DONE", Some(1.0), 1.0);
    recorded(&mut stale).disposition = DecisionRecordDisposition::Stale;
    let mut unknown = evaluation("DONE", Some(1.0), 1.0);
    unknown.recorded = None;
    let mut refused = evaluation("DONE", Some(1.0), 1.0);
    recorded(&mut refused).result.result = DecisionOutcome::Refused;
    let mut unchosen = evaluation("WAIT", Some(1.0), 0.0);
    recorded(&mut unchosen).result.result = DecisionOutcome::Answered {
        answers: BTreeMap::from([
            ("next_action".to_owned(), DecisionAnswer::Noul { noul: 1.0 }),
            ("verified".to_owned(), DecisionAnswer::Noul { noul: 0.0 }),
        ]),
    };
    vec![
        evaluation("WAIT", None, 0.0),
        picked("ESCALATE", 1.0, 1.0, 0.0),
        unchosen,
        stale,
        unknown,
        refused,
    ]
}

#[tokio::test]
async fn untrusted_goal_results_authorize_no_report() -> crate::Result<()> {
    for result in refused_goals() {
        let script = Script::new([vec![say("I claim this is complete."), ended(false)]]);
        let engine = super::super::super::tests::engine(vec![], &script);
        let this_run = assigned_run(&[], 16_384);
        let native = goals([result]);
        let prepared = PreparedDurableTask {
            execution_deadline: native.inputs.execution_deadline,
            inputs: native.inputs.clone(),
        };
        let output = run(&engine, &this_run, &native, &prepared).await?;
        assert!(output.task.is_none());
        assert!(output.recovery.is_some());
        assert_eq!(
            output.result.outcome,
            crate::ResultOutcome::Failed(crate::Failure {
                class: None,
                detail: "the run was stopped before it finished".into(),
            })
        );
        assert!(output.result.content.is_empty());
        assert_eq!(
            native
                .requests
                .lock()
                .expect("fixture mutex is unpoisoned")
                .len(),
            1
        );
    }
    Ok(())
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
    // A dev task's checks: two below the bar continue, then its statement holds
    // at 0.97 while DONE has probability 0.43 and confidence 0.24. A held
    // statement also outranks a CONTINUE that clears its own threshold.
    let dev = vec![
        judged("CONTINUE", [0.02, 0.02, 0.96], 0.95, 0.03),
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

/// A goal check whose next action picks `choice` with probability
/// `probability` at `confidence`, the rest shared by the other options, and
/// whose one statement scores `statement`.
fn picked(choice: &str, probability: f64, confidence: f64, statement: f64) -> DecisionEvaluation {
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
async fn judged_run(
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
const PRODUCTION_CONTINUE: DecisionThreshold = DecisionThreshold {
    probability_bps: 8_000,
    confidence_bps: 7_000,
};

#[tokio::test]
async fn a_blocked_answer_reports_blocked_with_its_call() -> crate::Result<()> {
    let capture = Capture::install();
    let (output, requests, _) = judged_run(vec![picked("BLOCKED", 0.95, 0.95, 0.0)], None).await?;
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Blocked);
    assert_eq!(
        report.decision_call_id.as_deref(),
        requests
            .first()
            .map(|request| request.operation_id.as_str()),
        "the stop keeps the call the daemon checks it against"
    );
    assert!(
        output
            .result
            .content
            .starts_with("I need the deploy key.\n\nThe goal check picked BLOCKED")
    );
    let unavailable: Vec<_> = capture
        .events()
        .into_iter()
        .filter(|event| event.field("event") == Some("task_goal_unavailable"))
        .collect();
    assert!(unavailable.is_empty(), "{unavailable:?}");
    Ok(())
}

#[tokio::test]
async fn a_done_or_wait_that_falls_short_reports_blocked() -> crate::Result<()> {
    // DONE with its statement at 0.89, under the fixture's 0.90 bar; WAIT at
    // confidence 0.89, and WAIT at probability 0.89, each under 0.90.
    for check in [
        picked("DONE", 1.0, 1.0, 0.89),
        picked("WAIT", 1.0, 0.89, 0.0),
        picked("WAIT", 0.89, 1.0, 0.0),
    ] {
        let (output, requests, _) = judged_run(vec![check], None).await?;
        let report = output.task.ok_or_else(crate::decision::unavailable)?;
        assert_eq!(report.disposition, DurableTaskDisposition::Blocked);
        assert_eq!(requests.len(), 1);
    }
    Ok(())
}

#[tokio::test]
async fn a_continue_missing_its_probability_reports_blocked_unsure() -> crate::Result<()> {
    let (output, requests, sent) = judged_run(
        vec![picked("CONTINUE", 0.78, 0.71, 0.0)],
        Some(PRODUCTION_CONTINUE),
    )
    .await?;
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Blocked);
    assert!(report.decision_call_id.is_some());
    assert!(
        output
            .result
            .content
            .ends_with("Tell the fleet how to go on with `agentsfleet fleet steer`."),
        "{}",
        output.result.content
    );
    assert_eq!(
        (requests.len(), sent),
        (1, 1),
        "the run stopped at the unsure check"
    );
    Ok(())
}

// Value: protects=an unsure check partway through a run stops the run and
// asks the person, whose reply wakes the task (owner, Dec 04, 2026);
// fails_when=the run keeps working on an unsure check; seam=the root loop's
// goal check between action groups.
#[tokio::test]
async fn an_unsure_check_mid_run_stops_and_asks_the_person() -> crate::Result<()> {
    let (output, requests, sent) = judged_run(
        vec![
            picked("CONTINUE", 0.78, 0.71, 0.0),
            picked("DONE", 0.97, 0.97, 0.97),
        ],
        Some(PRODUCTION_CONTINUE),
    )
    .await?;
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Blocked);
    assert_eq!(
        (requests.len(), sent),
        (1, 1),
        "group 2 never ran after the unsure check"
    );
    assert!(
        output.result.content.contains("Tell the fleet how to go on"),
        "{}",
        output.result.content
    );
    Ok(())
}

#[tokio::test]
async fn a_continue_clearing_its_threshold_still_continues() -> crate::Result<()> {
    let (output, requests, sent) = judged_run(
        vec![
            picked("CONTINUE", 0.93, 0.91, 0.0),
            picked("DONE", 0.97, 0.97, 0.97),
        ],
        Some(PRODUCTION_CONTINUE),
    )
    .await?;
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Complete);
    assert_eq!(
        (requests.len(), sent),
        (2, 2),
        "the first check continued the run"
    );
    Ok(())
}

#[tokio::test]
async fn an_unknown_choice_or_refused_call_is_still_unavailable() -> crate::Result<()> {
    let mut refused = evaluation("DONE", Some(1.0), 1.0);
    recorded(&mut refused).result.result = DecisionOutcome::Refused;
    for check in [picked("ESCALATE", 1.0, 1.0, 0.0), refused] {
        let capture = Capture::install();
        let (output, _, _) = judged_run(vec![check], None).await?;
        assert!(output.task.is_none(), "an unusable answer reports nothing");
        let failed = capture.only("task_goal_unavailable");
        assert_eq!(failed.field("error_code"), Some("UZ-INTERNAL-003"));
    }
    Ok(())
}
