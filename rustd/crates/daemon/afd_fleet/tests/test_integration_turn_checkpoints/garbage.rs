//! Cleanup rechecks references after storage-lock waits and purges an object once.

use super::{Case, Checked, files, storage::Files};
use crate::support::Fixtures;
use af_core::id::Uuid7;
use af_wire::{
    durable_task::{CheckpointObjectStatus, CheckpointPlaintext},
    run::{
        CheckpointOperationId, TurnCheckpointAbandon, TurnCheckpointAction as Action,
        TurnCheckpointObjects, TurnCheckpointRef, TurnCheckpointResponse as Response,
    },
};
use afd_fleet::durable_task::{
    CheckpointMaintenanceCursor, DurableTaskDependencies, DurableTaskLifecycle as _, DurableTasks,
};
use sqlx::{Connection as _, Postgres, Transaction};
use std::time::Duration;
use tokio::sync::oneshot;

#[tokio::test]
async fn turn_references_survive_an_orphan_snapshot_and_purge_shared_storage_only_after_retention()
-> Checked {
    let files =
        Files::for_case(Case::with_fixtures(Fixtures::create_isolated().await).await?).await?;
    let object = orphan(&files).await?;
    let (plan, history) = files::begin(&files).await?;
    let reference = TurnCheckpointRef {
        checkpoint_id: plan.checkpoint_id.clone(),
        pin_id: CheckpointOperationId(plan.pin.id.clone()),
    };
    let tasks = tasks(&files);
    race(&files, &tasks, &object, &reference).await?;
    files::publish(&files, plan, history, reference, object.as_str()).await?;
    age_object(&files, &object).await?;
    let live = tasks
        .maintain_checkpoints(&mut CheckpointMaintenanceCursor::default())
        .await?;
    assert_eq!(
        (live.objects, live.purged),
        (0, 0),
        "a ready turn reference protects old physical content"
    );
    assert_storage(&files, &object, true).await?;
    let mut connection = files.case.fixtures.database.acquire().await?;
    sqlx::query(
        "WITH moved AS (DELETE FROM loops.active_turns WHERE id=$1 RETURNING *)
         INSERT INTO loops.done_turns
           (id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status,
            producer, producer_key, payload_digest, request_json, reply_provider, reply_address,
            resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at,
            settled_at, durable_task_id, durable_task_generation, durable_task_activity,
            durable_task_activity_sequence, opening_counted, created_at)
         SELECT id, sequence, thread_id, fleet_id, workspace_id, kind, actor, status,
                producer, producer_key, payload_digest, request_json, reply_provider, reply_address,
                resumes_turn_id, run_fence, input_run_id, input_fence, opened_at, interpreted_at,
                clock_timestamp()-interval '15 days', durable_task_id, durable_task_generation,
                durable_task_activity, durable_task_activity_sequence, (opened_at IS NOT NULL),
                created_at
         FROM moved",
    )
    .bind(&files.case.acquired.turn_id)
    .execute(&mut *connection)
    .await?;
    drop(connection);
    let mut cursor = CheckpointMaintenanceCursor::default();
    let removed = tasks.maintain_checkpoints(&mut cursor).await?;
    assert_eq!((removed.owners, removed.objects, removed.purged), (1, 1, 1));
    assert_storage(&files, &object, false).await?;
    assert_eq!(tasks.maintain_checkpoints(&mut cursor).await?.purged, 0);
    files.finish().await;
    Ok(())
}

pub(super) fn tasks(files: &Files) -> DurableTasks {
    let turns = afd_turns::Turns::new(
        files.case.fixtures.database.clone(),
        files.case.fixtures.bus().clone(),
        af_crypto::entropy::Entropy::new(),
    );
    let mut dependencies = DurableTaskDependencies::from(&files.case.fixtures.plane());
    dependencies.storage = Some(files.storage.clone());
    DurableTasks::new(files.case.runs.clone(), turns, dependencies)
}

async fn orphan(files: &Files) -> Checked<Uuid7> {
    let (plan, _) = files::begin(files).await?;
    let reference = TurnCheckpointRef {
        checkpoint_id: plan.checkpoint_id,
        pin_id: CheckpointOperationId(plan.pin.id),
    };
    let object = files::uploaded_chunk(files, &reference).await?;
    files
        .execute(Action::Abandon(TurnCheckpointAbandon {
            checkpoint: reference,
        }))
        .await?;
    files
        .case
        .tasks()
        .maintain_checkpoints(&mut CheckpointMaintenanceCursor::default())
        .await?;
    let id = Uuid7::parse(&object.object_id)?;
    once_committed(files, &id).await?;
    age_object(files, &id).await?;
    Ok(id)
}

async fn age_object(files: &Files, object: &Uuid7) -> Checked {
    let mut connection = files.case.fixtures.database.acquire().await?;
    sqlx::query("UPDATE runner.checkpoint_objects SET updated_at=clock_timestamp()-interval '2 hours',reclaim_after_at=clock_timestamp()-interval '2 hours' WHERE id=$1")
        .bind(object).execute(&mut *connection).await?;
    Ok(())
}

/// Marks `object` stored, as the generation that committed it left it before
/// retention dropped that generation's references: the orphan is content a
/// new capture may reuse.
async fn once_committed(files: &Files, object: &Uuid7) -> Checked {
    let mut connection = files.case.fixtures.database.acquire().await?;
    sqlx::query("UPDATE runner.checkpoint_objects SET verified_at=clock_timestamp() WHERE id=$1")
        .bind(object)
        .execute(&mut *connection)
        .await?;
    Ok(())
}

async fn race(
    files: &Files,
    tasks: &DurableTasks,
    object: &Uuid7,
    reference: &TurnCheckpointRef,
) -> Checked {
    let mut connection = files.case.fixtures.database.acquire().await?;
    let mut held = connection.begin().await?;
    let controller: i32 = sqlx::query_scalar(
        "SELECT pg_backend_pid() FROM runner.checkpoint_objects WHERE id=$1 FOR UPDATE",
    )
    .bind(object)
    .fetch_one(&mut *held)
    .await?;
    let (ready, start) = oneshot::channel();
    let registration = files.execute(Action::Objects(TurnCheckpointObjects {
        checkpoint: reference.clone(),
        objects: vec![CheckpointPlaintext {
            sha256: af_core::etag::sha256_hex(files::CONTENT),
            size: u64::try_from(files::CONTENT.len())?,
            kind: "file".to_owned(),
        }],
    }));
    let collecting = async {
        start.await?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>(
            tasks
                .maintain_checkpoints(&mut CheckpointMaintenanceCursor::default())
                .await?,
        )
    };
    let (registered, collected, released) = tokio::join!(
        registration,
        collecting,
        release_after_both_waits(files, held, controller, ready)
    );
    released?;
    let Response::Objects(objects) = registered? else {
        return Err("registered reused content".into());
    };
    assert_eq!(objects.len(), 1);
    let reused = objects.first().ok_or("reused object")?;
    assert_eq!(reused.object_id, object.as_str());
    assert!(matches!(reused.status, CheckpointObjectStatus::Reused));
    let collected: afd_fleet::durable_task::CheckpointMaintenance = collected?;
    assert_eq!((collected.objects, collected.purged), (0, 0));
    assert_storage(files, object, true).await
}

async fn release_after_both_waits(
    files: &Files,
    held: Transaction<'_, Postgres>,
    controller: i32,
    ready: oneshot::Sender<()>,
) -> Checked {
    let mut observer = files.case.fixtures.database.acquire().await?;
    let registration = waiting(&mut observer, controller).await?;
    ready.send(()).map_err(|()| "collector disappeared")?;
    // Registration holds the storage lock while waiting on the object. Cleanup selected
    // the orphan before waiting behind that same lock owner, so its snapshot is old.
    waiting(&mut observer, registration).await?;
    held.commit().await?;
    Ok(())
}

async fn waiting(connection: &mut sqlx::PgConnection, blocker: i32) -> Checked<i32> {
    Ok(tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let pid: Option<i32> = sqlx::query_scalar("SELECT pid FROM pg_stat_activity WHERE $1=ANY(pg_blocking_pids(pid)) ORDER BY pid LIMIT 1")
                .bind(blocker).fetch_optional(&mut *connection).await?;
            if let Some(pid) = pid { return Ok::<_, sqlx::Error>(pid); }
            tokio::task::yield_now().await;
        }
    }).await??)
}

async fn assert_storage(files: &Files, object: &Uuid7, live: bool) -> Checked {
    let mut connection = files.case.fixtures.database.acquire().await?;
    let (exists, pending): (bool, bool) = sqlx::query_as(
        "SELECT
        EXISTS (SELECT 1 FROM runner.checkpoint_objects WHERE id=$1),
        EXISTS (SELECT 1 FROM runner.checkpoint_purges WHERE checkpoint_object_id=$1)",
    )
    .bind(object)
    .fetch_one(&mut *connection)
    .await?;
    assert_eq!(exists, live);
    assert!(!pending);
    Ok(())
}
