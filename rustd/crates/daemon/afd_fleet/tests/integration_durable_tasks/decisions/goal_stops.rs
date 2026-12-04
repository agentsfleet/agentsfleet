//! A task the goal check stopped settles `blocked` with the cause its recorded
//! call gives, and a stop the record does not support is refused.

use std::collections::BTreeMap;

use af_core::{error_code, test_util::trace::Capture};
use af_wire::{
    decision::{DecisionAnswer, DecisionOutcome, DecisionResult},
    durable_task::{DurableTaskDisposition, DurableTaskReport, DurableTaskState},
    report::ReportRequest,
};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTaskReportOwner as _};
use std::sync::Arc;

use super::super::{
    fixture::{Case, exercise, id},
    report_settlement,
};
use super::{
    fixture::Decisions,
    goal_evidence::{accepted, decided, goal, report},
};

/// What the runner says when it stops a task for the check's pick.
const RUNNER_REPLY: &str =
    "The deploy key is missing.\n\nThe goal check picked BLOCKED for this task.";

/// Leaves every statement unmet and `choice` picked with `probability` at
/// `confidence`, the rest of the distribution shared by the other options.
fn stopped_at(choice: &str, probability: f64, confidence: f64) -> impl FnOnce(&mut DecisionResult) {
    let choice = choice.to_owned();
    move |result: &mut DecisionResult| {
        let answers = match &mut result.result {
            DecisionOutcome::Answered { answers } => Some(answers),
            _ => None,
        }
        .expect("the fixture answers every question");
        for answer in answers.values_mut() {
            if let DecisionAnswer::Noul { noul } = answer {
                *noul = 0.0;
            }
        }
        let mut probabilities: BTreeMap<String, f64> = ["CONTINUE", "WAIT", "DONE", "BLOCKED"]
            .into_iter()
            .map(|option| (option.to_owned(), (1.0 - probability) / 3.0))
            .collect();
        probabilities.insert(choice.clone(), probability);
        answers.insert(
            "next_action".to_owned(),
            DecisionAnswer::Choice {
                choice,
                confidence: Some(confidence),
                probabilities,
            },
        );
    }
}

/// Reports `semantic` through the ordinary report with `RUNNER_REPLY`, and
/// returns the settled reason, the turn's answer and the thread's turn count.
#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
async fn settled(
    fixture: &Decisions<'_>,
    semantic: DurableTaskReport,
) -> (Option<String>, String, i64) {
    let case = fixture.case;
    let durable_task_id = id(&semantic.durable_task.durable_task_id);
    let request = ReportRequest {
        response_text: std::borrow::Cow::Borrowed(RUNNER_REPLY),
        ..report_settlement::request(case, Some(semantic))
    };
    let mut plane = case.held.fixtures.plane();
    plane.durable_task_reports = Some(Arc::new(fixture.tasks.clone()));
    let capture = Capture::install();
    plane
        .report_with(
            &case.held.runner,
            &request,
            af_core::clock::after(case.held.now, crate::report_seed::SLICE),
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("the financial report settles");
    let reason = capture
        .only("dt_transition")
        .field("reason")
        .map(str::to_owned);
    let snapshot = fixture
        .tasks
        .read(&case.scope, &durable_task_id)
        .await
        .expect("settled task");
    assert_eq!(snapshot.context.state, DurableTaskState::Blocked);
    let (answer, turns): (String, i64) = sqlx::query_as(
        "SELECT e.answer_text, (SELECT count(*) FROM thread.turns t WHERE t.thread_id = e.thread_id) \
         FROM thread.turns e WHERE e.id = $1",
    )
    .bind(&case.held.turn_id)
    .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("observer"))
    .await
    .expect("the turn reads");
    (reason, answer, turns)
}

/// `semantic` prepares nothing, and the refusal logged says `code`.
#[expect(
    clippy::future_not_send,
    reason = "a thread-local trace `Capture` lives across `.await`; one thread polls it"
)]
async fn refused(
    fixture: &Decisions<'_>,
    semantic: DurableTaskReport,
    code: error_code::ErrorCode,
) {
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
    assert!(prepared.is_none(), "the stop is not prepared");
    assert_eq!(
        capture
            .only("dt_report_evidence_refused")
            .field("error_code"),
        Some(code.as_str())
    );
}

// Value: protects=a stop the goal check picked settles blocked with its own
// reason and the runner's reply, and queues nothing; fails_when=a judged block
// is read as a failed save, or the reply is replaced by a notice;
// seam=the production reserve, receipt, preparation and report verbs over live
// Postgres; no_claim=the reply's wording, which the runner owns.
#[tokio::test]
async fn a_goal_blocked_report_settles_blocked() {
    exercise(async |case: &Case| {
        let fixture = Decisions::create(case).await;
        let task = accepted(&fixture).await;
        let call = decided(&fixture, goal(), &task, stopped_at("BLOCKED", 0.95, 0.95)).await;
        let before = case.counts().await.2;
        let (reason, answer, turns) = settled(
            &fixture,
            report(&task, DurableTaskDisposition::Blocked, call),
        )
        .await;
        assert_eq!(reason.as_deref(), Some("goal_blocked"));
        assert_eq!(answer, RUNNER_REPLY, "the runner's reply is kept");
        assert_eq!(turns, before, "a judged block queues no continuation");
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=a failed save, which names no call, keeps its own reason;
// fails_when=every Blocked is read as a goal stop; seam=the ordinary report
// over live Postgres.
#[tokio::test]
async fn a_blocked_report_naming_no_call_is_still_a_failed_save() {
    exercise(async |case: &Case| {
        let fixture = Decisions::create(case).await;
        let task = accepted(&fixture).await;
        let mut saved = report(&task, DurableTaskDisposition::Blocked, String::new());
        saved.decision_call_id = None;
        let (reason, _, _) = settled(&fixture, saved).await;
        assert_eq!(reason.as_deref(), Some("prerequisite_unavailable"));
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=an unsure check's stop settles with its own reason;
// fails_when=one reason is given to every stop; seam=the production verbs over
// live Postgres, under the production profile's 0.80/0.70 continue threshold.
#[tokio::test]
async fn a_goal_uncertain_report_settles_blocked() {
    exercise(async |case: &Case| {
        let fixture = Decisions::create(case).await;
        let task = accepted(&fixture).await;
        let call = decided(&fixture, goal(), &task, stopped_at("CONTINUE", 0.78, 0.71)).await;
        let (reason, _, _) = settled(
            &fixture,
            report(&task, DurableTaskDisposition::Blocked, call),
        )
        .await;
        assert_eq!(reason.as_deref(), Some("goal_uncertain"));
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=a stop the recorded call contradicts is refused;
// fails_when=a Blocked naming a call is accepted unchecked; seam=report
// preparation over live Postgres.
#[tokio::test]
async fn a_block_the_recorded_call_contradicts_is_refused() {
    exercise(async |case: &Case| {
        let fixture = Decisions::create(case).await;
        let task = accepted(&fixture).await;
        let clear = decided(&fixture, goal(), &task, stopped_at("CONTINUE", 0.93, 0.91)).await;
        refused(
            &fixture,
            report(&task, DurableTaskDisposition::Blocked, clear),
            error_code::DURABLE_TASK_INPUT_AMBIGUOUS,
        )
        .await;
        // `known_result` holds every statement: the task is done, not stopped.
        let held = decided(&fixture, goal(), &task, |_| {}).await;
        refused(
            &fixture,
            report(&task, DurableTaskDisposition::Blocked, held),
            error_code::DURABLE_TASK_INPUT_AMBIGUOUS,
        )
        .await;
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}

// Value: protects=a stop naming another run's call is refused; fails_when=the
// call is looked up by id alone; seam=report preparation over live Postgres,
// with a real sibling run's recorded BLOCKED.
#[tokio::test]
async fn a_block_naming_another_runs_call_is_refused() {
    exercise(async |case: &Case| {
        let fixture = Decisions::create(case).await;
        let task = accepted(&fixture).await;
        let sibling = case.sibling().await;
        let other = Decisions::create(&sibling).await;
        let theirs = accepted(&other).await;
        let call = decided(&other, goal(), &theirs, stopped_at("BLOCKED", 0.95, 0.95)).await;
        refused(
            &fixture,
            report(&task, DurableTaskDisposition::Blocked, call),
            error_code::DURABLE_TASK_STALE_STATE,
        )
        .await;
        other.model.finish().await.expect("sibling model cleanup");
        sibling.held.fixtures.cleanup().await;
        fixture.model.finish().await.expect("model cleanup");
    })
    .await;
}
