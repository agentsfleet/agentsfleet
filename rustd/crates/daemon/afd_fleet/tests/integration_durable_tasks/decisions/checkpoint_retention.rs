//! Expired capture cleanup transfers custody into an opaque remote-delete receipt.

use af_core::id::Uuid7;
use af_wire::durable_task::{CheckpointMode, CheckpointObjectsInput, CheckpointPlaintext};
use afd_fleet::durable_task::{CheckpointMaintenanceCursor, DurableTaskLifecycle as _};

use super::{
    super::fixture::{Case, exercise, id},
    checkpoint::{input, valid},
    checkpoint_remote::configured,
    checkpoint_server::Server,
    fixture::Decisions,
};

#[tokio::test]
async fn expired_capture_erases_wrapped_keys_and_acknowledges_the_remote_delete_once() {
    exercise(retention).await;
}

async fn retention(case: &Case) {
    let server = Server::start().await;
    let fixture = Decisions::create(case).await;
    let task = fixture.bind_goal().await;
    let tasks = configured(&fixture, &server).await;
    let (plan, objects) = capture(&tasks, case, &task).await;
    let object = id(&objects.items.first().expect("registered object").object_id);
    let mut cursor = CheckpointMaintenanceCursor::default();
    let retained = tasks
        .maintain_checkpoints(&mut cursor)
        .await
        .expect("live custody survives");
    assert_eq!(retained.objects, 0);
    assert_eq!(retained.owners, 0);
    expire(case, &id(&task.durable_task_id), &plan, &object).await;
    let removed = tasks
        .maintain_checkpoints(&mut cursor)
        .await
        .expect("expired capture cleanup");
    assert_eq!(
        (
            removed.owners,
            removed.bases,
            removed.objects,
            removed.purged,
            removed.deferred
        ),
        (1, 1, 1, 1, 0)
    );
    assert_erased(case, &object).await;
    let repeated = tasks
        .maintain_checkpoints(&mut cursor)
        .await
        .expect("repeat collection");
    assert_eq!(
        repeated.purged, 0,
        "an acknowledged remote delete is never acknowledged twice"
    );
    assert_terminal_receipts_swept(case, &tasks, &id(&task.durable_task_id), &mut cursor).await;
    fixture.model.finish().await.expect("model cleanup");
    server.finish().await;
}

async fn expire(
    case: &Case,
    task: &Uuid7,
    plan: &af_wire::durable_task::CheckpointPlan,
    object: &Uuid7,
) {
    // Deterministically age this isolated test's actual capture, without sleeping
    // or forging a successful upload or terminal task result.
    let mut connection = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("expiry fixture");
    sqlx::query("UPDATE runner.checkpoint_pins SET expires_at = now() - interval '2 hours', operation_expires_at = now() - interval '2 hours' WHERE checkpoint_id IN (SELECT id FROM runner.checkpoints WHERE durable_task_id = $1)")
        .bind(task).execute(&mut *connection).await.expect("expired writer");
    sqlx::query(
        "UPDATE runner.checkpoints SET expires_at = now() - interval '2 hours' WHERE id = $1",
    )
    .bind(id(&plan.checkpoint_id))
    .execute(&mut *connection)
    .await
    .expect("expired transfer");
    sqlx::query(
        "UPDATE runner.checkpoint_bases SET updated_at = now() - interval '2 hours' WHERE id = $1",
    )
    .bind(plan.base_id.as_deref().map(id))
    .execute(&mut *connection)
    .await
    .expect("aged base");
    sqlx::query("UPDATE runner.checkpoint_objects SET updated_at = now() - interval '2 hours', reclaim_after_at = now() - interval '2 hours' WHERE id = $1")
        .bind(object).execute(&mut *connection).await.expect("aged object");
    sqlx::query(
        "UPDATE fleet.durable_tasks SET checkpoint_cleanup_at = now() - interval '2 hours' WHERE id = $1",
    )
    .bind(task)
    .execute(&mut *connection)
    .await
    .expect("due owner");
}

async fn assert_erased(case: &Case, object: &Uuid7) {
    let mut connection = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("custody observer");
    let custody: (bool, bool) = sqlx::query_as("SELECT EXISTS (SELECT 1 FROM runner.checkpoint_objects WHERE id = $1), EXISTS (SELECT 1 FROM runner.checkpoint_purges WHERE checkpoint_object_id = $1)")
        .bind(object).fetch_one(&mut *connection).await.expect("erasure receipt");
    assert_eq!(
        custody,
        (false, false),
        "private key erased and acknowledged purge row deleted"
    );
    drop(connection);
}

async fn assert_terminal_receipts_swept(
    case: &Case,
    tasks: &afd_fleet::durable_task::DurableTasks,
    task: &Uuid7,
    cursor: &mut CheckpointMaintenanceCursor,
) {
    let scope = format!("{}:durable_task:{task}:checkpoint", case.scope.workspace_id);
    let mut connection = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("receipt observer");
    let before: i64 =
        sqlx::query_scalar("SELECT count(*) FROM thread.replay_receipts WHERE scope = $1")
            .bind(&scope)
            .fetch_one(&mut *connection)
            .await
            .expect("task receipts before sweep");
    assert!(before > 0, "task plan wrote at least one replay receipt");
    sqlx::query(
        "UPDATE fleet.durable_tasks SET terminal_at = now() - interval '8 days', checkpoint_cleanup_at = now() - interval '1 minute' WHERE id = $1",
    )
    .bind(task)
    .execute(&mut *connection)
    .await
    .expect("terminal task past retention");
    drop(connection);

    tasks
        .maintain_checkpoints(cursor)
        .await
        .expect("terminal receipt sweep");

    let mut connection = case
        .held
        .fixtures
        .database
        .acquire()
        .await
        .expect("receipt post-check");
    let (after, cleanup_due): (i64, bool) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM thread.replay_receipts WHERE scope = $1), (SELECT checkpoint_cleanup_at IS NOT NULL FROM fleet.durable_tasks WHERE id = $2)",
    )
    .bind(&scope)
    .bind(task)
    .fetch_one(&mut *connection)
    .await
    .expect("task receipts after sweep");
    assert_eq!(
        (after, cleanup_due),
        (0, false),
        "terminal task sweep erases task retry receipts and clears cleanup schedule"
    );
    drop(connection);
}

async fn capture(
    tasks: &afd_fleet::durable_task::DurableTasks,
    case: &Case,
    task: &af_wire::durable_task::DecisionDurableTaskVersion,
) -> (
    af_wire::durable_task::CheckpointPlan,
    af_wire::durable_task::CheckpointObjectsPage,
) {
    let mut request = input(
        task,
        case,
        CheckpointMode::RetainBase,
        None,
        &"0".repeat(40),
    );
    request.new_bytes =
        af_chunk_store::stored_ceiling(4, af_wire::durable_task::CheckpointCipher::Aes256Gcm);
    let plan = tasks
        .plan_checkpoint(case.run(), &valid(request))
        .await
        .expect("capture");
    let objects = tasks
        .register_checkpoint_objects(
            case.run(),
            &id(&plan.checkpoint_id),
            &valid(CheckpointObjectsInput {
                fencing_token: case.run().fencing_token,
                durable_task: task.clone(),
                pin_id: plan.pin.id.clone(),
                objects: vec![CheckpointPlaintext {
                    sha256: "a".repeat(64),
                    size: 4,
                    kind: "file".into(),
                }],
            }),
        )
        .await
        .expect("unuploaded allocated object");
    (plan, objects)
}
