//! Owner retention precedes orphan collection; remote deletion keeps durable custody.

mod owners;
mod purge;

use crate::{
    Result,
    durable_task::{DurableTasks, transaction},
    error::query,
};
use af_core::id::Uuid7;
use sqlx::PgConnection;
use std::{collections::BTreeMap, time::Duration};

/// How long a claimed purge stays claimed (`purge_claim.sql`): a remote delete
/// whose reply was lost is due again after this window so a wake or deadline
/// pass retries it without racing an in-flight delete.
pub const CHECKPOINT_MAINTENANCE_PERIOD: Duration = Duration::from_mins(5);

/// Reads the exact duration until the earliest checkpoint retention, orphan, or
/// purge deadline, or `None` when no checkpoint maintenance work is scheduled.
pub(in crate::durable_task) async fn next_due_delay(
    tasks: &DurableTasks,
) -> Result<Option<Duration>> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let delay_secs: Option<f64> = sqlx::query_scalar(include_str!("../sql/next_due.sql"))
        .bind(tasks.dependencies.storage.is_some())
        .bind(tasks.runs.limits().turn_checkpoints.retention_seconds())
        .bind(tasks.times().orphan_seconds())
        .fetch_one(&mut **connection)
        .await
        .map_err(query("read next due checkpoint maintenance deadline"))?;
    transaction::recycle(connection);
    let Some(secs) = delay_secs else {
        return Ok(None);
    };
    if secs <= 0.0 || !secs.is_finite() {
        return Ok(Some(Duration::ZERO));
    }
    Ok(Some(Duration::from_secs_f64(secs)))
}

/// Emits a best-effort post-commit `af.checkpoint.maintenance.wake` hint.
pub(crate) async fn wake_maintenance(bus: &afd_bus::Handle) {
    let subject = afd_bus::Subject::CheckpointMaintenanceWake;
    let outcome = bus.publish(&subject, "").await;
    afd_bus::observe_notification(&subject, outcome);
}

/// One bounded pass; the daemon supervises cancellation of the owning future.
pub(in crate::durable_task) async fn maintain(
    tasks: &DurableTasks,
    cursor: &mut crate::durable_task::CheckpointMaintenanceCursor,
) -> Result<crate::durable_task::CheckpointMaintenance> {
    let mut result = crate::durable_task::CheckpointMaintenance::default();
    let (removed, deferred) = tasks
        .runs
        .maintain_turn_checkpoints(&mut cursor.turn_after)
        .await?;
    result.owners = removed;
    result.deferred = deferred;
    let Some(storage) = tasks.dependencies.storage.as_ref() else {
        return Ok(result);
    };
    let (owners, deferred) = owners::retain(tasks, cursor).await?;
    result.owners += owners;
    result.deferred += deferred;
    result.bases = owners::bases(tasks).await?;
    result.objects = orphans(tasks).await?;
    let (purged, deferred) = purge::run(tasks, storage).await?;
    result.purged = purged;
    result.deferred += deferred;
    Ok(result)
}

async fn orphans(tasks: &DurableTasks) -> Result<u64> {
    let mut removed = 0;
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let candidates: Vec<Candidate> = sqlx::query_as(include_str!("../sql/orphans.sql"))
        .bind(tasks.times().orphan_seconds())
        .bind(tasks.times().gc_batch())
        .fetch_all(&mut **connection)
        .await
        .map_err(query("page genuinely unreferenced private objects"))?;
    transaction::recycle(connection);
    let mut workspaces: BTreeMap<Uuid7, Vec<Uuid7>> = BTreeMap::new();
    for object in candidates {
        workspaces
            .entry(object.workspace_id)
            .or_default()
            .push(object.id);
    }
    for (workspace, ids) in workspaces {
        removed += erase_orphans(tasks, &workspace, &ids).await?;
    }
    Ok(removed)
}

async fn erase_orphans(tasks: &DurableTasks, workspace: &Uuid7, ids: &[Uuid7]) -> Result<u64> {
    let mut removed = 0;
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    if lock(&mut tx, workspace).await? {
        // A second statement observes refs committed while the first waited for object locks.
        let _locked: Vec<Uuid7> = sqlx::query_scalar(include_str!("../sql/orphan_lock.sql"))
            .bind(workspace)
            .bind(ids)
            .fetch_all(&mut *tx)
            .await
            .map_err(query("serialize object tombstones against new references"))?;
        let tombstoned: Vec<Uuid7> =
            sqlx::query_scalar(include_str!("../sql/orphan_tombstone.sql"))
                .bind(workspace)
                .bind(ids)
                .fetch_all(&mut *tx)
                .await
                .map_err(query("tombstone only the freshly rechecked orphan set"))?;
        removed += sqlx::query(include_str!("../sql/orphan_delete.sql"))
            .bind(workspace)
            .bind(&tombstoned)
            .execute(&mut *tx)
            .await
            .map_err(query(
                "erase object rows while retaining opaque purge custody",
            ))?
            .rows_affected();
    }
    tx.commit()
        .await
        .map_err(query("commit orphan custody transfer to durable purges"))?;
    transaction::recycle(connection);
    Ok(removed)
}

#[derive(sqlx::FromRow)]
struct Candidate {
    id: Uuid7,
    workspace_id: Uuid7,
}

async fn lock(connection: &mut PgConnection, workspace: &Uuid7) -> Result<bool> {
    let parent: Option<Uuid7> = sqlx::query_scalar(crate::durable_task::sql::LOCK_WORKSPACE)
        .bind(workspace)
        .fetch_optional(&mut *connection)
        .await
        .map_err(query("hold private storage workspace"))?;
    if parent.is_none() {
        return Ok(false);
    }
    super::lock_storage(connection, workspace).await?;
    Ok(true)
}
