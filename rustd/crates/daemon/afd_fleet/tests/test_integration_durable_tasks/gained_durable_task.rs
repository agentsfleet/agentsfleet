//! A plain chat's run that binds a durable task mid-run continues accepting
//! mid-run usage reports under its existing fencing token.

use afd_fleet::durable_task::DurableTaskLifecycle as _;

use super::fixture::{Case, exercise};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_run_that_binds_a_durable_task_keeps_renewing() {
    exercise(gained).await;
}

async fn gained(case: &Case) {
    let held = &case.held;
    let plane = held.fixtures.plane();
    plane
        .record_usage_report(
            &held.runner,
            &held.issued.run_id,
            held.fence.as_u64(),
            &[],
            held.now,
        )
        .await
        .expect("the plain run accepts usage reports");

    case.tasks
        .bind(case.run(), &case.plan("gained-task", 1))
        .await
        .expect("the run binds a task");
    let after = plane
        .record_usage_report(
            &held.runner,
            &held.issued.run_id,
            held.fence.as_u64(),
            &[],
            held.now,
        )
        .await;

    assert!(
        after.is_ok(),
        "the task-bound run accepts usage reports: {after:?}"
    );
}
