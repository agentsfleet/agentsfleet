//! Same-run retry of an incremental capture over a reused shared base.

use af_core::error_code;
use af_wire::durable_task::{CheckpointMode, CheckpointPlanInput};

use super::super::super::fixture::{Case, exercise, id};
use super::super::checkpoint::{input, storage};
use super::fixture::{H0, IssuedTaskRun};
use super::shared_base::{base_request, plan, save, two_runs, version};

fn incremental_request(case: &Case, run: &IssuedTaskRun, base_id: &str) -> CheckpointPlanInput {
    let mut request = input(
        &version(run),
        case,
        CheckpointMode::Incremental,
        Some(base_id.to_owned()),
        H0,
    );
    request.fencing_token = run.fence;
    request
}

// Value: protects=a task run that abandons an incremental capture mid-flight
// (such as `retry_reused_base_capture` after a vanished sibling-base chunk) can
// immediately plan and commit a replacement incremental capture on the same run
// and fence; fails_when=`abandon_capture.sql` leaves the same run's unfinished
// incremental plan pending, causing `uq_checkpoints_durable_task_id_pending`
// (`UZ-INTERNAL-002`) on retry; why_new=existing shared-base tests stopped at
// base reuse and `reused_base_retry.rs` mocked the daemon without the pending
// unique index; seam=the production checkpoint plan and commit verbs over live
// Postgres.
#[tokio::test]
async fn integration_same_run_incremental_retry_abandons_prior_pending_plan() {
    exercise(retry_after_aborted_incremental).await;
}

async fn retry_after_aborted_incremental(case: &Case) {
    let (fixture, server, [run_a, run_b]) = Box::pin(two_runs(case)).await;
    let tasks = storage(&fixture);

    // Task A saves the shared base; task B reuses it as ready.
    let planned_a = plan(&tasks, case, &run_a, base_request(case, &run_a))
        .await
        .expect("A allocates the base");
    let _saved_a = save(&tasks, case, &run_a, &planned_a)
        .await
        .expect("A saves the base");
    let reused_b = plan(&tasks, case, &run_b, base_request(case, &run_b))
        .await
        .expect("B reuses A's ready base");
    let base_id = reused_b
        .base_id
        .as_deref()
        .expect("reused base carries its id");

    // Task B starts an incremental plan, replays the same operation_id (idempotent),
    // then aborts before commit (e.g. vanished chunk) and retries with a new
    // operation_id on the exact same run and fence.
    let first_req = incremental_request(case, &run_b, base_id);
    let first = plan(&tasks, case, &run_b, first_req.clone())
        .await
        .expect("B's first incremental plan succeeds");
    let replayed = plan(&tasks, case, &run_b, first_req)
        .await
        .expect("replaying the same operation_id returns the live plan");
    assert!(replayed.replayed);
    assert_eq!(replayed.checkpoint_id, first.checkpoint_id);
    let retry = plan(
        &tasks,
        case,
        &run_b,
        incremental_request(case, &run_b, base_id),
    )
    .await
    .expect(
        "B's same-run incremental retry abandons the unfinished plan instead of UZ-INTERNAL-002",
    );
    assert_ne!(retry.checkpoint_id, first.checkpoint_id);

    // The superseded plan is abandoned and its writer pin is released.
    let ended: (bool, bool) = sqlx::query_as(
        "SELECT c.abandoned_at IS NOT NULL, p.released_at IS NOT NULL
         FROM runner.checkpoints c
         JOIN runner.checkpoint_pins p ON p.checkpoint_id = c.id
         WHERE c.id = $1 AND p.id = $2",
    )
    .bind(id(&first.checkpoint_id))
    .bind(id(&first.pin.id))
    .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("db"))
    .await
    .expect("read superseded incremental plan and writer pin");
    assert_eq!(
        ended,
        (true, true),
        "prior pending incremental plan is abandoned and its writer pin released"
    );

    // Late commit on the superseded plan is refused; the replacement commits cleanly.
    let late = save(&tasks, case, &run_b, &first)
        .await
        .expect_err("abandoned incremental plan cannot commit");
    assert_eq!(late.code(), error_code::DURABLE_TASK_STALE_STATE);
    let committed = save(&tasks, case, &run_b, &retry)
        .await
        .expect("replacement incremental plan commits cleanly");
    assert!(committed.manifest_root.is_some());

    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}
