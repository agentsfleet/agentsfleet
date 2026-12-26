//! Same-run retry of an incremental capture over a reused shared base.

use af_core::{error_code, etag::sha256_hex};
use af_crypto::checkpoint_digest;
use af_wire::durable_task::{
    CHECKPOINT_FILE_KIND, CheckpointCommitInput, CheckpointMode, CheckpointObjectStatus,
    CheckpointObjectsInput, CheckpointPlaintext, CheckpointPlan, CheckpointPlanInput,
};
use afd_fleet::durable_task::{DurableTaskLifecycle as _, DurableTasks};

use super::super::super::fixture::{Case, exercise, id};
use super::super::checkpoint::{input, storage, valid};
use super::fixture::{H0, IssuedTaskRun};
use super::shared_base::{base_request, plan, save, two_runs, version};

const UNVERIFIED_CHUNK: &[u8] = b"unverified incremental chunk superseded on retry";

fn incremental_request(case: &Case, run: &IssuedTaskRun, base_id: &str) -> CheckpointPlanInput {
    let mut request = input(
        &version(run),
        case,
        CheckpointMode::Incremental,
        Some(base_id.to_owned()),
        H0,
    );
    request.fencing_token = run.fence;
    request.new_bytes = 4096;
    request.logical_bytes = UNVERIFIED_CHUNK.len() as u64;
    request.entry_count = 1;
    request
}

async fn register_chunk(
    tasks: &DurableTasks,
    case: &Case,
    run: &IssuedTaskRun,
    planned: &CheckpointPlan,
) -> CheckpointObjectStatus {
    let page = tasks
        .register_checkpoint_objects(
            run.durable_run(&case.held.runner),
            &id(&planned.checkpoint_id),
            &valid(CheckpointObjectsInput {
                fencing_token: run.fence,
                durable_task: version(run),
                pin_id: planned.pin.id.clone(),
                objects: vec![CheckpointPlaintext {
                    kind: CHECKPOINT_FILE_KIND.to_owned(),
                    sha256: sha256_hex(UNVERIFIED_CHUNK),
                    size: UNVERIFIED_CHUNK.len() as u64,
                }],
            }),
        )
        .await
        .expect("register chunk on incremental plan");
    page.items.first().expect("one registered object").status
}

async fn seed_reused_base(
    tasks: &DurableTasks,
    case: &Case,
    run_a: &IssuedTaskRun,
    run_b: &IssuedTaskRun,
) -> String {
    let planned_a = plan(tasks, case, run_a, base_request(case, run_a))
        .await
        .expect("A allocates the base");
    let _saved_a = save(tasks, case, run_a, &planned_a)
        .await
        .expect("A saves the base");
    let reused_b = plan(tasks, case, run_b, base_request(case, run_b))
        .await
        .expect("B reuses A's ready base");
    reused_b.base_id.expect("reused base carries its id")
}

async fn read_plan_and_pin_state(case: &Case, planned: &CheckpointPlan) -> (bool, bool) {
    sqlx::query_as(
        "SELECT c.abandoned_at IS NOT NULL, p.released_at IS NOT NULL
         FROM runner.checkpoints c
         JOIN runner.checkpoint_pins p ON p.checkpoint_id = c.id
         WHERE c.id = $1 AND p.id = $2",
    )
    .bind(id(&planned.checkpoint_id))
    .bind(id(&planned.pin.id))
    .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("db"))
    .await
    .expect("read checkpoint plan and writer pin state")
}

async fn assert_late_commit_refused(
    tasks: &DurableTasks,
    case: &Case,
    run: &IssuedTaskRun,
    abandoned: &CheckpointPlan,
) {
    let late = tasks
        .commit_checkpoint(
            run.durable_run(&case.held.runner),
            &id(&abandoned.checkpoint_id),
            &valid(CheckpointCommitInput {
                fencing_token: run.fence,
                durable_task: version(run),
                pin_id: abandoned.pin.id.clone(),
                manifest_root: checkpoint_digest::manifest_root([]),
                history_digest: checkpoint_digest::history_root([]),
                covered_input_sequence: 0,
                effect_watermark: 0,
                uploaded: Vec::new(),
            }),
        )
        .await
        .expect_err("abandoned incremental plan cannot commit directly");
    assert_eq!(late.code(), error_code::DURABLE_TASK_STALE_STATE);
}

// Value: protects=a task run that abandons an incremental capture mid-flight
// (such as `retry_reused_base_capture` after a vanished sibling-base chunk) can
// immediately plan, supersede unverified objects, and commit a replacement
// incremental capture on the same run and fence; fails_when=`abandon_capture.sql`
// leaves the same run's unfinished incremental plan pending or its writer pin
// unreleased, causing `uq_checkpoints_durable_task_id_pending` (`UZ-INTERNAL-002`)
// or `Busy` stalls on retry; why_new=existing shared-base tests stopped at base
// reuse and `reused_base_retry.rs` mocked the daemon without the pending unique
// index; seam=the production checkpoint plan, object registration, and commit
// verbs over live Postgres.
#[tokio::test]
async fn test_integration_same_run_incremental_retry_abandons_prior_pending_plan() {
    exercise(retry_after_aborted_incremental).await;
}

async fn retry_after_aborted_incremental(case: &Case) {
    let (fixture, server, [run_a, run_b]) = Box::pin(two_runs(case)).await;
    let tasks = storage(&fixture);
    let base_id = seed_reused_base(&tasks, case, &run_a, &run_b).await;

    let first_req = incremental_request(case, &run_b, &base_id);
    let first = plan(&tasks, case, &run_b, first_req.clone())
        .await
        .expect("B's first incremental plan succeeds");
    let replayed = plan(&tasks, case, &run_b, first_req)
        .await
        .expect("replaying the same operation_id returns the live plan");
    assert!(replayed.replayed);
    assert_eq!(replayed.checkpoint_id, first.checkpoint_id);
    assert!(matches!(
        register_chunk(&tasks, case, &run_b, &first).await,
        CheckpointObjectStatus::Missing,
    ));

    let retry = plan(
        &tasks,
        case,
        &run_b,
        incremental_request(case, &run_b, &base_id),
    )
    .await
    .expect("same-run incremental retry abandons the unfinished plan");
    assert_ne!(retry.checkpoint_id, first.checkpoint_id);
    assert_eq!(read_plan_and_pin_state(case, &first).await, (true, true));
    assert!(matches!(
        register_chunk(&tasks, case, &run_b, &retry).await,
        CheckpointObjectStatus::Missing,
    ));

    assert_late_commit_refused(&tasks, case, &run_b, &first).await;
    let mut final_req = incremental_request(case, &run_b, &base_id);
    final_req.new_bytes = 0;
    final_req.logical_bytes = 0;
    final_req.entry_count = 0;
    let final_plan = plan(&tasks, case, &run_b, final_req)
        .await
        .expect("clean replacement plan supersedes unverified retry");
    let committed = save(&tasks, case, &run_b, &final_plan)
        .await
        .expect("replacement incremental plan commits cleanly");
    assert!(committed.manifest_root.is_some());

    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

// Value: protects=an incremental capture on the same run never abandons an
// unfinished `RetainBase` capture or retires its repository base; fails_when=
// `abandon_capture.sql` omits `AND task_state->>'mode' = $5`, allowing a
// same-run incremental plan over an older ready base to abandon the live
// `RetainBase` plan and retire its unfinished base row; why_new=existing
// `unfinished_base` tests roll back in `base::select` so deleting the mode
// guard went undetected; seam=the production `plan_checkpoint` verb over live
// Postgres.
#[tokio::test]
async fn test_integration_same_run_incremental_plan_never_abandons_pending_retain_base() {
    exercise(pending_retain_base_survives_incremental).await;
}

async fn pending_retain_base_survives_incremental(case: &Case) {
    let (fixture, server, [run_a, run_b]) = Box::pin(two_runs(case)).await;
    let tasks = storage(&fixture);

    // Task A commits a ready base under toolbox A.
    let planned_a = plan(&tasks, case, &run_a, base_request(case, &run_a))
        .await
        .expect("A allocates ready base");
    let saved_a = save(&tasks, case, &run_a, &planned_a)
        .await
        .expect("A commits ready base");
    let ready_base_id = saved_a.base_id.expect("committed base id");

    // Task B holds an unfinished RetainBase capture under a distinct toolbox digest.
    let mut base_b_req = base_request(case, &run_b);
    base_b_req.toolbox_digest = "e".repeat(64);
    let pending_base_plan = plan(&tasks, case, &run_b, base_b_req)
        .await
        .expect("B allocates a distinct unfinished base");

    // An Incremental plan on the same run over ready_base_id must NOT abandon
    // B's pending RetainBase or retire pending_base_id.
    let refused = plan(
        &tasks,
        case,
        &run_b,
        incremental_request(case, &run_b, &ready_base_id),
    )
    .await
    .expect_err("pending RetainBase blocks same-run incremental capture");
    assert_eq!(refused.code(), error_code::INTERNAL_DB_QUERY);
    assert_eq!(
        read_plan_and_pin_state(case, &pending_base_plan).await,
        (false, false),
    );
    assert!(
        !read_base_retired(
            case,
            pending_base_plan
                .base_id
                .as_deref()
                .expect("pending base id"),
        )
        .await,
        "pending RetainBase row must remain unretired"
    );

    server.finish().await;
    fixture.model.finish().await.expect("fixture cleanup");
}

async fn read_base_retired(case: &Case, base_id: &str) -> bool {
    sqlx::query_scalar("SELECT retired_at IS NOT NULL FROM runner.checkpoint_bases WHERE id = $1")
        .bind(id(base_id))
        .fetch_one(&mut *case.held.fixtures.database.acquire().await.expect("db"))
        .await
        .expect("read pending base retirement")
}
