//! A task the goal check stopped settles `blocked` with the cause its recorded
//! call gives, and a stop the record does not support is refused.

use std::collections::BTreeMap;

use af_core::{error_code, test_util::trace::Capture};
use af_observability::{
    metrics::{
        declared::durable_task as declared,
        label::durable_task::{DurableTaskOperation, DurableTaskOutcome},
    },
    semconv,
    test_util::Capture as Metrics,
};
use af_wire::{
    decision::{DecisionAnswer, DecisionOutcome, DecisionResult},
    durable_task::{DurableTaskDisposition, DurableTaskReport, DurableTaskState},
    report::ReportRequest,
};
use afd_fleet::durable_task::DurableTaskLifecycle as _;
use std::sync::Arc;

use super::super::{
    fixture::{Case, exercise, id},
    report_settlement,
};
use super::{
    fixture::Decisions,
    goal_evidence::{accepted, decided, goal, refused, report},
};

/// What the runner says when it stops a task for the check's pick.
const RUNNER_REPLY: &str = "The deploy key is missing.\n\nThe goal check judged this task blocked.";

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
        effort_fallback: None,
        artifacts: Vec::new(),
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
        "SELECT e.answer_text, \
                ((SELECT count(*) FROM loops.active_turns t WHERE t.fleet_id = e.fleet_id) \
                 + (SELECT count(*) FROM loops.done_turns t WHERE t.fleet_id = e.fleet_id)) \
         FROM loops.done_turns e WHERE e.id = $1",
    )
    .bind(&case.held.turn_id)
    .fetch_one(
        &mut *case
            .held
            .fixtures
            .database
            .acquire()
            .await
            .expect("observer"),
    )
    .await
    .expect("the turn reads");
    (reason, answer, turns)
}

/// The report commits counted with `outcome` so far in this process.
fn commits(metrics: &Metrics, outcome: DurableTaskOutcome) -> u64 {
    metrics.sum(
        declared::DURABLE_TASK_OPERATIONS_TOTAL.wire_name(),
        &[
            (
                semconv::LABEL_OPERATION,
                DurableTaskOperation::ReportCommit.as_str(),
            ),
            (semconv::LABEL_OUTCOME, outcome.as_str()),
        ],
    )
}

// Value: protects=a stop the goal check picked settles blocked with its own
// reason and the runner's reply, queues nothing, and counts as a blocked
// commit; fails_when=a judged block is read as a failed save or counted as
// accepted, or the reply is replaced by a notice; seam=the production reserve,
// receipt, preparation and report verbs over live Postgres; no_claim=the
// reply's wording, which the runner owns.
#[tokio::test]
async fn a_goal_blocked_report_settles_blocked() {
    // `BLOCKED` at any confidence settles `goal_blocked`; `DONE` with an unmet
    // statement now hands back to the fleet as `Continue` instead of blocking.
    for pick in ["BLOCKED"] {
        exercise(async |case: &Case| {
            let metrics = Metrics::install();
            let fixture = Decisions::create(case).await;
            let task = accepted(&fixture).await;
            let call = decided(&fixture, goal(), &task, stopped_at(pick, 0.95, 0.95)).await;
            let before = case.counts().await.2;
            let counted = [DurableTaskOutcome::Blocked, DurableTaskOutcome::Accepted]
                .map(|outcome| commits(&metrics, outcome));
            let (reason, answer, turns) = settled(
                &fixture,
                report(&task, DurableTaskDisposition::Blocked, call),
            )
            .await;
            assert_eq!(reason.as_deref(), Some("goal_blocked"), "{pick}");
            assert_eq!(answer, RUNNER_REPLY, "the runner's reply is kept");
            assert_eq!(
                turns,
                before + 1,
                "a judged block writes one stop report turn and queues no continuation"
            );
            assert_eq!(
                [DurableTaskOutcome::Blocked, DurableTaskOutcome::Accepted]
                    .map(|outcome| commits(&metrics, outcome)),
                [counted[0] + 1, counted[1]],
                "a judged block counts as blocked, not accepted"
            );
            fixture.model.finish().await.expect("model cleanup");
        })
        .await;
    }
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

// Value: protects=an explicit `CONTINUE` or `WAIT` proceeds at any finite
// confidence instead of halting as uncertain; fails_when=a low-confidence
// `CONTINUE` or `WAIT` authorizes a `Blocked` stop; seam=the production verbs
// over live Postgres.
#[tokio::test]
async fn a_low_confidence_continue_or_wait_refuses_a_blocked_stop() {
    for (pick, probability, confidence) in [("CONTINUE", 0.78, 0.71), ("WAIT", 0.78, 0.91)] {
        exercise(async |case: &Case| {
            let fixture = Decisions::create(case).await;
            let task = accepted(&fixture).await;
            let call = decided(
                &fixture,
                goal(),
                &task,
                stopped_at(pick, probability, confidence),
            )
            .await;
            refused(
                &fixture,
                report(&task, DurableTaskDisposition::Blocked, call),
                error_code::DURABLE_TASK_INPUT_AMBIGUOUS,
            )
            .await;
            fixture.model.finish().await.expect("model cleanup");
        })
        .await;
    }
}

// Value: protects=a stop the recorded call contradicts or cannot support is
// refused, and the task settles `completion_unverified`; fails_when=a Blocked
// naming a call is accepted unchecked; seam=report preparation and the report
// verb over live Postgres.
#[tokio::test]
async fn a_block_the_recorded_call_contradicts_is_refused() {
    exercise(async |case: &Case| {
        let fixture = Decisions::create(case).await;
        let task = accepted(&fixture).await;
        // A clearing `CONTINUE` or `WAIT` contradicts the stop; a pick the
        // question does not offer is refused before the rule reads it.
        for (pick, code) in [
            ("CONTINUE", error_code::DURABLE_TASK_INPUT_AMBIGUOUS),
            ("WAIT", error_code::DURABLE_TASK_INPUT_AMBIGUOUS),
            ("ESCALATE", error_code::DURABLE_TASK_STALE_STATE),
        ] {
            let call = decided(&fixture, goal(), &task, stopped_at(pick, 0.93, 0.91)).await;
            refused(
                &fixture,
                report(&task, DurableTaskDisposition::Blocked, call),
                code,
            )
            .await;
        }
        // `known_result` holds every statement: the task is done, not stopped.
        let held = decided(&fixture, goal(), &task, |_| {}).await;
        refused(
            &fixture,
            report(&task, DurableTaskDisposition::Blocked, held.clone()),
            error_code::DURABLE_TASK_INPUT_AMBIGUOUS,
        )
        .await;
        let (reason, _, _) = settled(
            &fixture,
            report(&task, DurableTaskDisposition::Blocked, held),
        )
        .await;
        assert_eq!(reason.as_deref(), Some("completion_unverified"));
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
