//! A report adds its measured work to the task and never stops it for the
//! total: the payer's wallet is the only spend bound.
use super::{
    fixture::{Case, exercise, id},
    report_settlement::request,
};
use af_wire::durable_task::{
    DecisionDurableTaskVersion, DurableTaskDisposition, DurableTaskReport,
};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTaskReportOwner as _};
use std::sync::Arc;

/// A thousand hours of measured running time.
/// Past 2^53 nanoseconds (about 116 days), where a JSON number loses
/// precision in a JavaScript reader.
const HEAVY_RUNNING_NANOS: i64 = 10_000_000_000_000_000;

#[tokio::test]
async fn heavy_measured_usage_never_exhausts_a_task_at_report() {
    exercise(async |case| {
        let task = bind(case).await;
        let durable_task = id(&task.durable_task_id);
        sqlx::query(
            "UPDATE fleet.durable_tasks SET used_running_nanos = $2, used_publications = 10000, \
             used_decision_calls = 10000, created_at = created_at - interval '365 days' \
             WHERE id = $1",
        )
        .bind(&durable_task)
        .bind(HEAVY_RUNNING_NANOS)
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
        .expect("a year old task with heavy usage");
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
                .is_some(),
            "heavy usage refuses no report evidence"
        );
        let mut plane = case.held.fixtures.plane();
        plane.durable_task_reports = Some(Arc::new(case.tasks.clone()));
        plane
            .report_with(
                &case.held.runner,
                &report,
                af_core::clock::after(case.held.now, crate::report_seed::SLICE),
                None,
                &mut af_observability::verb_span::VerbClock::untimed(),
            )
            .await
            .expect("the report settles");
        let saved = case
            .tasks
            .read(&case.scope, &durable_task)
            .await
            .expect("settled task");
        assert!(
            !saved.context.state.is_terminal(),
            "heavy usage ends nothing: {:?}",
            saved.context.state
        );
        assert!(
            saved.context.usage.running_nanos > HEAVY_RUNNING_NANOS,
            "the report's measured slice is added to the total"
        );
    })
    .await;
}

/// A one-goal task with the fixture run as its first run.
pub(super) async fn bind(case: &Case) -> DecisionDurableTaskVersion {
    let plan = Case::source_plan(case.held.turn_id.clone(), "bounded-report", 1);
    let result = case
        .tasks
        .bind(case.run(), &plan)
        .await
        .expect("accepted task");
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
