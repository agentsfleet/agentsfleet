//! Which goal results authorize a task report: held statements complete the
//! task whatever the next action says, a judged stop reports `Blocked` with
//! its call, and an untrusted record or an unusable answer reports nothing.

use super::goal_fixture::*;
use super::*;
use af_core::test_util::trace::Capture;

/// What a person reads when the goal check answered nothing they can use.
const UNREADABLE: &str = "we could not check whether the goal is met, because the check sent an answer we could not read";
/// What a person reads when the goal check could not be made at all.
const NOT_MADE: &str =
    "we could not check whether the goal is met, because the check could not be made";
/// What a person reads when the check's provider took no key of ours.
const KEY_REFUSED: &str = "we could not check whether the goal is met, because the check's model provider refused its key";
/// What a person reads when the check's provider rate-limited the request.
const RATE_LIMITED: &str = "we could not check whether the goal is met, because the check's model provider rate-limited the request";
/// What a person reads when the check's provider returned a server error.
const PROVIDER_ERROR: &str = "we could not check whether the goal is met, because the check's model provider returned a server error";
/// What a person reads when the check's provider refused the request itself.
const REQUEST_REFUSED: &str = "we could not check whether the goal is met, because the check's model provider refused the request";
/// What a person reads when nobody set the check's key.
const NO_KEY: &str = "we could not check whether the goal is met, because no key is set for the check's model provider";
/// What a person reads when the goal check never answered.
const LATE: &str =
    "we could not check whether the goal is met, because the check did not answer in time";

/// Results that authorize no report, each with the reason a person reads: an
/// answer the goal rule cannot read, and a record nobody may trust, even with
/// every statement held.
fn refused_goals() -> Vec<(DecisionEvaluation, &'static str)> {
    let mut stale = evaluation("DONE", Some(1.0), 1.0);
    recorded(&mut stale).disposition = DecisionRecordDisposition::Stale;
    let mut erased = evaluation("DONE", Some(1.0), 1.0);
    erased.recorded = None;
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
        (evaluation("WAIT", None, 0.0), UNREADABLE),
        (picked("ESCALATE", 1.0, 1.0, 0.0), UNREADABLE),
        (unchosen, UNREADABLE),
        (stale, UNREADABLE),
        (erased, UNREADABLE),
        (refused, UNREADABLE),
    ]
}

/// Checks that got no answer, each with the reason its own receipt gives.
fn unanswered_goals() -> Vec<(DecisionEvaluation, &'static str)> {
    use DecisionCallState::{Issued, NotSent, Unknown};
    let failed = |state, failure| DecisionEvaluation {
        call_id: PENDING.to_owned(),
        state,
        recorded: None,
        failure,
    };
    let unknown = |cause| failed(Unknown, Some(DecisionReceipt::Unknown { cause }));
    let status = |status| {
        unknown(DecisionUnavailableCause::ProviderStatus {
            status,
            retry_delay: DecisionRetryDelay::Unspecified,
        })
    };
    let cause = DecisionNotSentCause::Preflight;
    vec![
        (failed(Issued, None), LATE),
        (failed(Unknown, None), LATE),
        (unknown(DecisionUnavailableCause::Timeout), LATE),
        (status(401), KEY_REFUSED),
        (status(403), KEY_REFUSED),
        (status(400), REQUEST_REFUSED),
        (status(404), REQUEST_REFUSED),
        (status(429), RATE_LIMITED),
        (status(529), RATE_LIMITED),
        (status(500), PROVIDER_ERROR),
        (status(503), PROVIDER_ERROR),
        (unknown(DecisionUnavailableCause::Transport), NOT_MADE),
        (
            failed(NotSent, Some(DecisionReceipt::NotSent { cause })),
            NOT_MADE,
        ),
        (failed(NotSent, None), NOT_MADE),
    ]
}

// Value: protects=a person reads why the goal check gave no judgment;
// fails_when=a refused key or a call that was never made reads as a check that
// did not answer in time; seam=the check's own receipt, through the root loop
// and its report's detail.
#[tokio::test]
async fn untrusted_goal_results_authorize_no_report() -> crate::Result<()> {
    for (result, reason) in refused_goals().into_iter().chain(unanswered_goals()) {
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
                detail: reason.into(),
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

// Value: protects=a task run assigned no decision model says so instead of
// claiming it was stopped; fails_when=the missing assignment ends the run
// unnamed; seam=the assigned run and the loop's own goal assessment.
#[tokio::test]
async fn a_run_with_no_decision_model_says_its_goal_check_could_not_run() -> crate::Result<()> {
    let script = Script::new([vec![say("I claim this is complete."), ended(false)]]);
    let engine = super::super::super::tests::engine(vec![], &script);
    let mut this_run = assigned_run(&[], 16_384);
    this_run.decision = None;
    let native = goals([]);
    let prepared = PreparedDurableTask {
        execution_deadline: native.inputs.execution_deadline,
        inputs: native.inputs.clone(),
    };
    let output = run(&engine, &this_run, &native, &prepared).await?;
    assert!(output.task.is_none());
    assert_eq!(
        output.result.outcome,
        crate::ResultOutcome::Failed(crate::Failure {
            class: None,
            detail: "the task's goal check could not run, because no decision model is assigned to this run"
                .into(),
        })
    );
    Ok(())
}

// Value: protects=a task whose check the daemon refused says why: the workspace
// is out of credit, nobody set the check's key, or it could not be made;
// fails_when=a refusal reads as a check that gave no answer in time;
// seam=the daemon's own code on the goal check's reservation.
#[tokio::test]
async fn a_goal_check_the_daemon_refuses_says_why() -> crate::Result<()> {
    use af_core::error_code;
    for (refusal, reason) in [
        (
            error_code::RUN_RENEWAL_NO_CREDITS,
            "the task's goal check could not run, because the workspace is out of credit (add credit first)",
        ),
        (error_code::PROVIDER_PLATFORM_KEY_MISSING, NO_KEY),
        (error_code::DURABLE_TASK_DECISION_UNAVAILABLE, NOT_MADE),
    ] {
        let script = Script::new([vec![say("I claim this is complete."), ended(false)]]);
        let engine = super::super::super::tests::engine(vec![], &script);
        let mut native = goals([]);
        native.refusal = Some(refusal);
        let prepared = PreparedDurableTask {
            execution_deadline: native.inputs.execution_deadline,
            inputs: native.inputs.clone(),
        };
        let output = run(&engine, &assigned_run(&[], 16_384), &native, &prepared).await?;
        assert!(output.task.is_none());
        assert_eq!(
            output.result.outcome,
            crate::ResultOutcome::Failed(crate::Failure {
                class: None,
                detail: reason.into(),
            })
        );
    }
    Ok(())
}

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
            .starts_with("I need the deploy key.\n\nThe goal check judged this task blocked")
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
async fn a_done_or_wait_that_falls_short_continues_or_waits() -> crate::Result<()> {
    // DONE with an unmet statement (0.89 under 0.90) hands back to the fleet
    // (`Continue`) instead of blocking the person; WAIT proceeds as `Waiting`
    // at any finite confidence or probability without blocking.
    let (output, requests, _) = judged_run(vec![picked("DONE", 1.0, 1.0, 0.89)], None).await?;
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Continue);
    assert_eq!(requests.len(), 1);

    for check in [
        picked("WAIT", 1.0, 0.89, 0.0),
        picked("WAIT", 0.89, 1.0, 0.0),
    ] {
        let (output, requests, _) = judged_run(vec![check], None).await?;
        let report = output.task.ok_or_else(crate::decision::unavailable)?;
        assert_eq!(report.disposition, DurableTaskDisposition::Waiting);
        assert_eq!(requests.len(), 1);
    }
    Ok(())
}

#[tokio::test]
async fn a_continue_with_lower_confidence_proceeds_without_blocking() -> crate::Result<()> {
    let (output, requests, sent) = judged_run(
        vec![picked("CONTINUE", 0.78, 0.71, 0.0)],
        Some(PRODUCTION_CONTINUE),
    )
    .await?;
    let report = output.task.ok_or_else(crate::decision::unavailable)?;
    assert_eq!(report.disposition, DurableTaskDisposition::Continue);
    assert!(report.decision_call_id.is_some());
    assert_eq!(
        (requests.len(), sent),
        (1, 2),
        "CONTINUE proceeds to the next model step rather than blocking"
    );
    Ok(())
}

// Value: protects=a CONTINUE verdict with lower confidence keeps working
// instead of stopping mid-run; fails_when=the run blocks on finite CONTINUE
// confidence; seam=the root loop's goal check between action groups.
#[tokio::test]
async fn a_lower_confidence_continue_mid_run_proceeds_to_completion() -> crate::Result<()> {
    let (output, requests, sent) = judged_run(
        vec![
            picked("CONTINUE", 0.78, 0.71, 0.0),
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
        "group 2 ran after CONTINUE and completed the task"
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
