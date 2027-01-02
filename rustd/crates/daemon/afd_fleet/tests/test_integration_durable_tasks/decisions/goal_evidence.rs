//! A task's report is prepared only from its own goal decision at the reviewed
//! thresholds: a completion by its statements, a wait or a continuation by the
//! action it claims.

use af_core::{
    error_code::{self, ErrorCode},
    test_util::trace::Capture,
};
use af_wire::{
    decision::{DecisionAnswer, DecisionOutcome, DecisionResult},
    durable_task::{
        DecisionAssessment, DecisionDurableTaskVersion, DecisionReceipt, DurableTaskDisposition,
        DurableTaskReport,
    },
};
use afd_fleet::durable_task::DurableTaskReportOwner as _;

use super::super::{
    fixture::{Case, exercise},
    report_settlement,
};
use super::{
    fixture::{Decisions, request},
    reply::known_result,
    steps::choose,
};

/// An API-only task, bound to the fixture run.
pub(super) async fn accepted(fixture: &Decisions<'_>) -> DecisionDurableTaskVersion {
    fixture.bind_api_only_goal().await
}

/// Records `assessment` for `task` with its provider answers as `edit` leaves
/// them, returning the call's id.
pub(super) async fn decided(
    fixture: &Decisions<'_>,
    assessment: DecisionAssessment,
    task: &DecisionDurableTaskVersion,
    edit: impl FnOnce(&mut DecisionResult),
) -> String {
    let (_, body) = fixture
        .reserve(&fixture.reservation(assessment, Some(task.clone())))
        .await;
    let request = request(&body);
    let mut result = known_result(&request);
    edit(&mut result);
    fixture
        .record(&request.call_id, DecisionReceipt::Provider { result })
        .await;
    request.call_id
}

fn next_action(result: &mut DecisionResult, action: &str) {
    let answers = match &mut result.result {
        DecisionOutcome::Answered { answers } => Some(answers),
        _ => None,
    }
    .expect("the fixture answers every question");
    choose(answers, "next_action", action);
}

/// Scores every completion statement `score`.
fn statements_at(result: &mut DecisionResult, score: f64) {
    if let DecisionOutcome::Answered { answers } = &mut result.result {
        for answer in answers.values_mut() {
            if let DecisionAnswer::Noul { noul } = answer {
                *noul = score;
            }
        }
    }
}

pub(super) fn goal() -> DecisionAssessment {
    DecisionAssessment::Goal {
        action_group_id: afd_db::test_util::mint_id().into(),
    }
}

pub(super) fn report(
    task: &DecisionDurableTaskVersion,
    disposition: DurableTaskDisposition,
    call: String,
) -> DurableTaskReport {
    DurableTaskReport {
        durable_task: task.clone(),
        disposition,
        decision_call_id: Some(call),
        checkpoint_id: None,
        covered_input_sequence: 0,
        effect_watermark: 0,
    }
}

/// `semantic` prepares no report, and the refusal logged says `code`.
#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
pub(super) async fn refused(fixture: &Decisions<'_>, semantic: DurableTaskReport, code: ErrorCode) {
    let case = fixture.case;
    let capture = Capture::install();
    let prepared = fixture
        .tasks
        .prepare_report(
            case.run(),
            &report_settlement::request(case, Some(semantic)),
        )
        .await
        .expect("a refusal is answered, not raised");
    assert!(prepared.is_none(), "the report is not prepared");
    let event = capture.only("dt_report_evidence_refused");
    assert_eq!(event.field("error_code"), Some(code.as_str()));
}

/// The next action a dev goal check gave a finished task: muddled between
/// `DONE` and `BLOCKED`, below every threshold, while the statements held.
fn muddled(result: &mut DecisionResult) {
    let answers = match &mut result.result {
        DecisionOutcome::Answered { answers } => Some(answers),
        _ => None,
    }
    .expect("the fixture answers every question");
    answers.insert(
        "next_action".to_owned(),
        DecisionAnswer::Choice {
            choice: "BLOCKED".to_owned(),
            confidence: Some(0.62),
            probabilities: std::collections::BTreeMap::from([
                ("CONTINUE".to_owned(), 0.13),
                ("WAIT".to_owned(), 0.0),
                ("DONE".to_owned(), 0.38),
                ("BLOCKED".to_owned(), 0.49),
            ]),
        },
    );
}

// Value: protects=a completion is prepared when every accepted statement clears
// its floor, whatever the next action says, and refused when one falls short;
// fails_when=the statement floor is dropped or the next action still gates
// completion; why_new=the statements alone now decide done; seam=the production
// reserve, receipt and report-preparation verbs over live Postgres;
// no_claim=settlement after a prepared report.
#[tokio::test]
async fn a_completion_is_prepared_by_its_statements_alone() {
    exercise(async |case: &Case| {
        let fixture = Decisions::create(case).await;
        let task = accepted(&fixture).await;
        let unproved = decided(&fixture, goal(), &task, |result| {
            next_action(result, "DONE");
            statements_at(result, 0.5);
        })
        .await;
        refused(
            &fixture,
            report(&task, DurableTaskDisposition::Complete, unproved),
            error_code::DURABLE_TASK_INPUT_AMBIGUOUS,
        )
        .await;
        // `known_result` answers every statement at 1.0, above the profile's floor.
        let held = decided(&fixture, goal(), &task, muddled).await;
        let semantic = report(&task, DurableTaskDisposition::Complete, held);
        let prepared = fixture
            .tasks
            .prepare_report(
                case.run(),
                &report_settlement::request(case, Some(semantic)),
            )
            .await
            .expect("a completion its statements support prepares");
        assert!(prepared.is_some(), "the completion is prepared");
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=a continuation backed by a goal decision that leaves a
// statement unmet and says CONTINUE is prepared, and one whose statements hold
// is refused; fails_when=the continue threshold is not read, a decision-backed
// continuation is refused, or a done task is continued; seam=the production
// reserve, receipt and report-preparation verbs over live Postgres;
// no_claim=the continuation turn the settlement queues.
#[tokio::test]
async fn a_continuation_the_goal_decision_supports_is_prepared() {
    exercise(async |case: &Case| {
        let fixture = Decisions::create(case).await;
        let task = accepted(&fixture).await;
        // Held statements end the task done, whatever the next action says.
        let held = decided(&fixture, goal(), &task, |result| {
            next_action(result, "CONTINUE");
        })
        .await;
        refused(
            &fixture,
            report(&task, DurableTaskDisposition::Continue, held),
            error_code::DURABLE_TASK_INPUT_AMBIGUOUS,
        )
        .await;
        let call = decided(&fixture, goal(), &task, |result| {
            next_action(result, "CONTINUE");
            statements_at(result, 0.0);
        })
        .await;
        let semantic = report(&task, DurableTaskDisposition::Continue, call);
        let prepared = fixture
            .tasks
            .prepare_report(
                case.run(),
                &report_settlement::request(case, Some(semantic)),
            )
            .await
            .expect("a supported continuation prepares");
        assert!(prepared.is_some(), "the continuation is prepared");
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=a wait is prepared only when the goal decision's next action
// is WAIT; fails_when=the report's disposition is not compared with the
// decision's next action; seam=the production reserve, receipt and
// report-preparation verbs over live Postgres.
#[tokio::test]
async fn a_wait_the_goal_decision_does_not_name_is_ambiguous() {
    exercise(async |case: &Case| {
        let fixture = Decisions::create(case).await;
        let task = accepted(&fixture).await;
        let continuing = decided(&fixture, goal(), &task, |result| {
            next_action(result, "CONTINUE");
            statements_at(result, 0.0);
        })
        .await;
        refused(
            &fixture,
            report(&task, DurableTaskDisposition::Waiting, continuing),
            error_code::DURABLE_TASK_INPUT_AMBIGUOUS,
        )
        .await;
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=an escalation requires two independent paid checks at this
// task version; fails_when=one answer suffices or a real repeat is discarded;
// seam=production reservation, accounting and report preparation in Postgres.
#[tokio::test]
async fn a_no_progress_stop_needs_two_matching_assessments() {
    exercise(async |case| {
        let fixture = Decisions::create(case).await;
        let task = accepted(&fixture).await;
        let unmet = |result: &mut DecisionResult| {
            next_action(result, "CONTINUE");
            statements_at(result, 0.86);
        };
        let first = decided(&fixture, goal(), &task, unmet).await;
        refused(
            &fixture,
            report(&task, DurableTaskDisposition::Blocked, first),
            error_code::DURABLE_TASK_INPUT_AMBIGUOUS,
        )
        .await;
        // A failed physical request is neither a passing nor a second unmet
        // assessment. The subsequent successful check has a fresh group id.
        let (_, draft) = fixture.reserve(&fixture.goal_reservation(&task)).await;
        fixture
            .record(
                &request(&draft).call_id,
                DecisionReceipt::Unknown {
                    cause: af_wire::durable_task::DecisionUnavailableCause::ProviderStatus {
                        status: 400,
                        retry_delay: af_wire::durable_task::DecisionRetryDelay::Unspecified,
                    },
                },
            )
            .await;
        let second = decided(&fixture, goal(), &task, unmet).await;
        let semantic = report(&task, DurableTaskDisposition::Blocked, second.clone());
        assert_eq!(
            super::report_wait::completed(case, &fixture.tasks, semantic).await,
            af_wire::durable_task::DurableTaskState::Blocked
        );
        let reason: String =
            sqlx::query_scalar("SELECT reason FROM fleet.task_assessments WHERE id=$1")
                .bind(super::super::fixture::id(&second))
                .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("reader"))
                .await
                .expect("the last paid check remains attributable");
        assert_eq!(reason, "goal_no_progress");
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=only the latest paid check can end this task;
// fails_when=an old passing call hides a later unmet assessment on the same run;
// seam=production accounting, report validation and settlement in Postgres.
#[tokio::test]
async fn a_newer_unmet_assessment_supersedes_an_earlier_pass() {
    exercise(async |case| {
        let fixture = Decisions::create(case).await;
        let task = accepted(&fixture).await;
        let old = decided(&fixture, goal(), &task, muddled).await;
        let _new = decided(&fixture, goal(), &task, |result| {
            next_action(result, "CONTINUE");
            statements_at(result, 0.0);
        })
        .await;
        let claim = report(&task, DurableTaskDisposition::Complete, old);
        assert_eq!(
            super::report_wait::completed(case, &fixture.tasks, claim).await,
            af_wire::durable_task::DurableTaskState::Blocked
        );
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}
