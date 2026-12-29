//! Semantic refusal preserves financial settlement through the ordinary report path.

use super::fixture::{Case, exercise, id};
use af_core::id::Uuid7;
use af_observability::test_util::Capture as Metrics;
use af_wire::{
    durable_task::{
        DecisionDurableTaskVersion, DurableTaskDisposition, DurableTaskReport, DurableTaskState,
    },
    report::{Outcome, ReportCheckpoint, ReportRequest, ReportTelemetry},
};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTaskReportOwner as _};
use std::{borrow::Cow, sync::Arc};

pub(super) fn request(case: &Case, task: Option<DurableTaskReport>) -> ReportRequest<'_> {
    ReportRequest {
        effort_fallback: None,
        artifacts: Vec::new(),
        folded_through_sequence: None,
        durable_task: task,
        run_id: Cow::Borrowed(case.held.run_key.as_str()),
        turn_id: Cow::Borrowed(case.held.turn_id.as_str()),
        fencing_token: case.run().fencing_token,
        outcome: Outcome::Processed,
        failure_reason: None,
        failure_detail: Cow::Borrowed(""),
        response_text: Cow::Borrowed("The runner claims the requested work is complete."),
        tokens: 0,
        requests: af_wire::usage::RequestLines::default(),
        telemetry: ReportTelemetry {
            time_to_first_token_ms: 0,
            wall_ms: 1000,
            segments: None,
        },
        checkpoint: ReportCheckpoint {
            last_turn_id: Cow::Borrowed(case.held.turn_id.as_str()),
        },
        tool_calls: None,
        parked_until: None,
        memory: Vec::new(),
        share_overlay: None,
    }
}

async fn task(case: &Case, disposition: DurableTaskDisposition) -> DurableTaskReport {
    let bindings = case
        .tasks
        .bind(case.run(), &case.plan("report-goal", 1))
        .await
        .expect("accepted API-only task");
    let task = bindings
        .items
        .first()
        .expect("one task")
        .durable_task_id
        .as_ref()
        .expect("task owner");
    case.attach(task).await;
    let durable_task_id = task.to_string();
    DurableTaskReport {
        durable_task: DecisionDurableTaskVersion {
            durable_task_id,
            generation: 1,
        },
        disposition,
        decision_call_id: None,
        checkpoint_id: None,
        covered_input_sequence: 0,
        effect_watermark: 0,
    }
}

async fn settle(case: &Case, request: &ReportRequest<'_>, durable_task_id: &str) {
    let durable_task_id = id(durable_task_id);
    let mut plane = case.held.fixtures.plane();
    plane.durable_task_reports = Some(Arc::new(case.tasks.clone()));
    let now = af_core::clock::after(case.held.now, crate::report_seed::SLICE);
    plane
        .report_with(
            &case.held.runner,
            request,
            now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("ordinary financial report");
    let snapshot = case
        .tasks
        .read(&case.scope, &durable_task_id)
        .await
        .expect("settled task");
    assert_eq!(snapshot.context.state, DurableTaskState::Blocked);
    assert_eq!(snapshot.context.generation, 2);
    assert_eq!(snapshot.context.stop_generation, 1);
    assert!(snapshot.context.usage.running_nanos > 0);
    assert_accounted(case, &durable_task_id).await;
    plane
        .report_with(
            &case.held.runner,
            request,
            now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("terminal report retry");
    assert_eq!(
        case.tasks
            .read(&case.scope, &durable_task_id)
            .await
            .expect("stable replay"),
        snapshot
    );
}

#[tokio::test]
async fn native_blocked_report_settles_once_without_completion_claims() {
    exercise(async |case| {
        let task = task(case, DurableTaskDisposition::Blocked).await;
        let durable_task_id = task.durable_task.durable_task_id.clone();
        let report = request(case, Some(task));
        assert!(
            case.tasks
                .prepare_report(case.run(), &report)
                .await
                .expect("native blocked evidence")
                .is_some()
        );
        settle(case, &report, &durable_task_id).await;
    })
    .await;
}

#[tokio::test]
async fn missing_semantic_report_preserves_charges_and_blocks_unverified_completion() {
    exercise(async |case| {
        let task = task(case, DurableTaskDisposition::Complete).await;
        let report = request(case, None);
        assert!(
            case.tasks
                .prepare_report(case.run(), &report)
                .await
                .expect("ordinary report")
                .is_none()
        );
        settle(case, &report, &task.durable_task.durable_task_id).await;
    })
    .await;
}

// Value: protects=the person and the fleet read why a task is blocked, in its
// runner's words; fails_when=the turn's answer or the stop report drops the
// run's failure for the evidence sentence, an unexplained failure loses that
// sentence, or a run a person stopped reads as unverified and raises the alert;
// why_new=every cause read alike; seam=the report verb over Postgres.
#[tokio::test]
async fn a_task_blocked_by_its_runs_end_says_how_the_run_ended() {
    const UNVERIFIED: &str =
        "Work is blocked because its completion or recovery evidence could not be verified.";
    const STOPPED: &str = "Work is blocked because someone stopped its run. Resume the task to go \
         on from its last saved progress.";
    // The counter belongs to the process, which other tests share, so each
    // case reads the one series its end belongs to and asks only that it rose.
    for (outcome, detail, expected, counted_as) in [
        (
            Outcome::FleetError,
            "the goal check could not run.",
            "Work is blocked because its run ended without a result: the goal check could not \
             run. Resume the task to try again from its last saved progress.",
            "unverified",
        ),
        (Outcome::FleetError, "", UNVERIFIED, "unverified"),
        (Outcome::FleetError, " ", UNVERIFIED, "unverified"),
        (Outcome::Stopped, "", STOPPED, "accepted"),
    ] {
        exercise(async |case| {
            let task = task(case, DurableTaskDisposition::Complete).await;
            let report = ReportRequest {
                effort_fallback: None,
                outcome,
                failure_detail: Cow::Borrowed(detail),
                response_text: Cow::Borrowed(""),
                ..request(case, None)
            };
            let metrics = Metrics::install();
            let labels = [("operation", "report_commit"), ("outcome", counted_as)];
            let before = metrics.sum("agentsfleet_task_operations_total", &labels);
            settle(case, &report, &task.durable_task.durable_task_id).await;
            assert_eq!(told(case).await, (expected.to_owned(), expected.to_owned()));
            let after = metrics.sum("agentsfleet_task_operations_total", &labels);
            assert!(
                after > before,
                "{counted_as}: the alert reads only an unverified end"
            );
        })
        .await;
    }
}

/// What the settled turn answers, and the summary its stop report carries.
async fn told(case: &Case) -> (String, String) {
    sqlx::query_as(
        "SELECT e.answer_text, \
                (SELECT r.request_json->>'summary' FROM loops.active_turns r \
                 WHERE r.fleet_id = e.fleet_id AND r.request_json->>'kind' = 'durable_task_report') \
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
    .expect("the settled turn and its stop report read")
}

#[tokio::test]
async fn continuation_without_recovery_checkpoint_settles_but_never_wakes() {
    exercise(async |case| {
        let task = task(case, DurableTaskDisposition::Continue).await;
        let durable_task_id = task.durable_task.durable_task_id.clone();
        let report = request(case, Some(task));
        assert!(
            case.tasks
                .prepare_report(case.run(), &report)
                .await
                .expect("continuation preparation")
                .is_some()
        );
        settle(case, &report, &durable_task_id).await;
        // The source turn, the continuation the binding staged, and one blocked stop report.
        assert_eq!(case.counts().await, (1, 1, 3));
    })
    .await;
}

async fn assert_accounted(case: &Case, durable_task_id: &Uuid7) {
    let stored: i64 = sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM billing.usage_events WHERE run_id=$2) FROM fleet.tasks t WHERE t.id=$1",
    ).bind(durable_task_id).bind(&case.held.run_key)
        .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("financial observer"))
        .await.expect("task and measured charge committed together");
    assert_eq!(stored, 1);
    assert!(case.held.fixtures.turn_settled(&case.held.turn_id).await);
}

#[tokio::test]
async fn malformed_stale_and_unpaid_semantic_reports_never_prepare_a_permit() {
    exercise(async |case| {
        let input = task(case, DurableTaskDisposition::Blocked).await;
        let durable_task_id = id(&input.durable_task.durable_task_id);
        let before = case
            .tasks
            .read(&case.scope, &durable_task_id)
            .await
            .expect("running objective");
        for refused in invalid_reports(&input) {
            let report = request(case, Some(refused));
            assert!(
                case.tasks
                    .prepare_report(case.run(), &report)
                    .await
                    .expect("semantic refusal leaves transport available")
                    .is_none()
            );
            assert_eq!(
                case.tasks
                    .read(&case.scope, &durable_task_id)
                    .await
                    .expect("unchanged task"),
                before
            );
        }
        assert!(!case.held.fixtures.turn_settled(&case.held.turn_id).await);
        assert_eq!(case.counts().await, (1, 1, 2));
    })
    .await;
}

fn invalid_reports(original: &DurableTaskReport) -> Vec<DurableTaskReport> {
    let mut malformed = original.clone();
    "not-a-task-id".clone_into(&mut malformed.durable_task.durable_task_id);
    let mut stale = original.clone();
    stale.durable_task.generation = 2;
    let mut unpaid_complete = original.clone();
    unpaid_complete.disposition = DurableTaskDisposition::Complete;
    let mut unpaid_wait = original.clone();
    unpaid_wait.disposition = DurableTaskDisposition::Waiting;
    let mut missing_call = unpaid_complete.clone();
    missing_call.decision_call_id = Some(afd_db::test_util::mint_id().into());
    vec![malformed, stale, unpaid_complete, unpaid_wait, missing_call]
}
