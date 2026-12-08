//! Financial settlement exhausts original limits without minting another turn.
use super::{
    fixture::{Case, exercise, id},
    report_settlement::request,
};
use af_core::{error_code, id::Uuid7, test_util::trace::Capture};
use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskDisposition, DurableTaskLimits, DurableTaskReport,
    DurableTaskState,
};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTaskReportOwner as _};
use serde_json::Value;
use std::sync::Arc;

#[tokio::test]
async fn measured_report_runtime_exhausts_original_budget_without_reissuing_or_double_charging() {
    exercise(async |case| {
        let task = bind(
            case,
            DurableTaskLimits {
                running_seconds: 1,
                ..DurableTaskLimits::default()
            },
        )
        .await;
        Box::pin(settle(case, task, None)).await;
    })
    .await;
}

#[tokio::test]
async fn final_run_limit_refuses_continuation_before_missing_checkpoint_without_losing_payment() {
    exercise(async |case| {
        let task = bind(
            case,
            DurableTaskLimits {
                runs: 1,
                ..DurableTaskLimits::default()
            },
        )
        .await;
        Box::pin(settle(case, task, Some("run_limit_reached"))).await;
    })
    .await;
}

#[tokio::test]
async fn a_durable_task_over_its_model_budget_is_not_assigned() {
    exercise(async |case| {
        let task = bind(case, DurableTaskLimits::default()).await;
        sqlx::query("UPDATE fleet.durable_tasks SET used_model_nanos=max_model_nanos WHERE id=$1")
            .bind(id(&task.durable_task_id))
            .execute(
                &mut *case
                    .held
                    .fixtures
                    .database
                    .acquire()
                    .await
                    .expect("usage connection"),
            )
            .await
            .expect("model usage at the limit");
        let semantic = DurableTaskReport {
            durable_task: task.clone(),
            disposition: DurableTaskDisposition::Continue,
            decision_call_id: None,
            checkpoint_id: None,
            covered_input_sequence: 0,
            effect_watermark: 0,
        };
        // Refused report evidence is answered, not raised: the report
        // carries no task semantics, and the refusal's code is logged.
        let capture = Capture::install();
        let prepared = case
            .tasks
            .prepare_report(case.run(), &request(case, Some(semantic)))
            .await
            .expect("a refusal is not a fault");
        assert!(
            prepared.is_none(),
            "a task at its model limit owns no further work"
        );
        let refused = capture.only("dt_report_evidence_refused");
        assert_eq!(
            refused.field("error_code"),
            Some(error_code::DURABLE_TASK_LIMIT_EXHAUSTED.as_str())
        );
        drop(capture);
        let counts = case.counts().await;
        let mut plane = case.held.fixtures.plane();
        plane.durable_task_reports = Some(Arc::new(case.tasks.clone()));
        plane
            .report_with(
                &case.held.runner,
                &request(case, None),
                af_core::clock::after(case.held.now, crate::report_seed::SLICE),
                None,
                &mut af_observability::verb_span::VerbClock::untimed(),
            )
            .await
            .expect("financial settlement at the limit");
        let saved = case
            .tasks
            .read(&case.scope, &id(&task.durable_task_id))
            .await
            .expect("exhausted owner");
        assert_eq!(saved.context.state, DurableTaskState::Exhausted);
        assert_eq!(
            case.counts().await,
            (counts.0, counts.1, counts.2 + 1),
            "exhaustion writes one stop report turn and no continuation"
        );
    })
    .await;
}

/// A one-goal task under `limits`, with the fixture run as its first run.
pub(super) async fn bind(case: &Case, limits: DurableTaskLimits) -> DecisionDurableTaskVersion {
    let plan = Case::source_plan(case.held.turn_id.clone(), "bounded-report", 1, limits);
    let result = case
        .tasks
        .bind(case.run(), &plan)
        .await
        .expect("bounded accepted task");
    let task = result
        .items
        .first()
        .expect("one goal")
        .durable_task_id
        .as_ref()
        .expect("native task");
    case.attach(task).await;
    DecisionDurableTaskVersion {
        durable_task_id: task.to_string(),
        generation: 1,
    }
}

async fn settle(case: &Case, task: DecisionDurableTaskVersion, reason: Option<&str>) {
    let semantic = DurableTaskReport {
        durable_task: task.clone(),
        disposition: DurableTaskDisposition::Continue,
        decision_call_id: None,
        checkpoint_id: None,
        covered_input_sequence: 0,
        effect_watermark: 0,
    };
    let report = request(case, Some(semantic));
    assert!(
        case.tasks
            .prepare_report(case.run(), &report)
            .await
            .expect("current continuation evidence")
            .is_some()
    );
    let mut plane = case.held.fixtures.plane();
    plane.durable_task_reports = Some(Arc::new(case.tasks.clone()));
    let now = af_core::clock::after(case.held.now, crate::report_seed::SLICE);
    if reason.is_none() {
        Box::pin(report_after_preparation_deadline(
            case, &plane, &report, now,
        ))
        .await;
    } else {
        plane
            .report_with(
                &case.held.runner,
                &report,
                now,
                None,
                &mut af_observability::verb_span::VerbClock::untimed(),
            )
            .await
            .expect("financial settlement survives exhaustion");
    }
    let saved = exhausted(case, &task.durable_task_id, reason).await;
    let retained = evidence(case, &id(&task.durable_task_id)).await;
    // The source turn, the binding's continuation, and one exhaustion stop report (`M265_001` §5).
    assert_eq!(case.counts().await, (1, 1, 3));
    plane
        .report_with(
            &case.held.runner,
            &report,
            now,
            None,
            &mut af_observability::verb_span::VerbClock::untimed(),
        )
        .await
        .expect("financial report replay");
    assert_eq!(
        case.tasks
            .read(&case.scope, &id(&task.durable_task_id))
            .await
            .expect("unchanged exhausted task"),
        saved
    );
    assert_eq!(evidence(case, &id(&task.durable_task_id)).await, retained);
    // Replayed report writes no second stop report turn.
    assert_eq!(case.counts().await, (1, 1, 3));
}

async fn evidence(case: &Case, task: &Uuid7) -> Value {
    let mut connection = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("accounting observer");
    let row: (bool, i64, bool) = sqlx::query_as("SELECT t.terminal_at IS NOT NULL,(SELECT count(*) FROM billing.usage_events WHERE run_id=$2),EXISTS (SELECT 1 FROM exec.messages WHERE id=$3) FROM fleet.durable_tasks t WHERE t.id=$1")
        .bind(task).bind(&case.held.run_key).bind(&case.held.turn_id).fetch_one(&mut *connection).await.expect("committed task and original accounting");
    assert_eq!(row, (true, 1, true));
    sqlx::query_scalar("SELECT jsonb_build_object('event',(SELECT to_jsonb(e) FROM exec.messages e WHERE e.fleet_id=$1 AND e.id=$2 AND e.opened_at IS NOT NULL),'charges',(SELECT jsonb_agg(to_jsonb(u) ORDER BY u.seq) FROM billing.usage_events u WHERE u.run_id=$3),'run',(SELECT to_jsonb(l) FROM exec.attempts l WHERE l.id=$3))")
        .bind(&case.scope.fleet_id).bind(&case.held.turn_id).bind(&case.held.run_key)
        .fetch_one(&mut *connection).await.expect("original event charge and run snapshot")
}

async fn exhausted(
    case: &Case,
    task: &str,
    reason: Option<&str>,
) -> afd_fleet::durable_task::DurableTaskSnapshot {
    let saved = case
        .tasks
        .read(&case.scope, &id(task))
        .await
        .expect("exhausted owner");
    assert_eq!(saved.context.state, DurableTaskState::Exhausted);
    assert_eq!(
        (saved.context.generation, saved.context.stop_generation),
        (2, 1)
    );
    assert!(saved.context.usage.running_nanos > 0);
    if reason.is_none() {
        assert!(saved.context.usage.running_nanos >= 1_000_000_000);
    }
    saved
}

async fn report_after_preparation_deadline(
    case: &Case,
    plane: &afd_fleet::run::RunService,
    report: &af_wire::report::ReportRequest<'_>,
    now: jiff::Timestamp,
) {
    use sqlx::Connection as _;
    let mut connection = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("commit barrier");
    // The report statement locks the fleet's thread before it measures the
    // slice; holding the thread holds the report there.
    let mut held = connection.begin().await.expect("thread barrier");
    let pid: i32 =
        sqlx::query_scalar("SELECT pg_backend_pid() FROM exec.lanes WHERE fleet_id=$1 FOR UPDATE")
            .bind(&case.scope.fleet_id)
            .fetch_one(&mut *held)
            .await
            .expect("hold the report's thread row");
    let mut untimed = af_observability::verb_span::VerbClock::untimed();
    let reporting = plane.report_with(&case.held.runner, report, now, None, &mut untimed);
    let release = async {
        observe_report_commit(case, pid).await;
        // Preparation has finished and commit owns the original report. Advance
        // to its actual database deadline, without inventing a runtime cursor.
        sqlx::query("SELECT pg_sleep(GREATEST(0,EXTRACT(EPOCH FROM run_expires_at-clock_timestamp()))) FROM exec.attempts WHERE id=$1")
            .bind(&case.held.run_key).execute(&mut *held).await.expect("original task runtime reaches its native ceiling");
        held.commit()
            .await
            .expect("allow original report accounting");
    };
    let (result, ()) = Box::pin(tokio::time::timeout(
        std::time::Duration::from_secs(4),
        async { tokio::join!(reporting, release) },
    ))
    .await
    .expect("report deadline barrier is bounded");
    result.expect("original expired run still settles measured work");
}

async fn observe_report_commit(case: &Case, pid: i32) {
    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            let blocked: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM pg_stat_activity WHERE $1=ANY(pg_blocking_pids(pid)))",
            )
            .bind(pid)
            .fetch_one(
                &mut *case
                    .held
                    .fixtures
                    .database
                    .acquire()
                    .await
                    .expect("report lock observer"),
            )
            .await
            .expect("native commit thread lock wait");
            if blocked {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("report reaches commit after live preparation");
}
