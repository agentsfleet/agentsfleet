//! Batched remote deletion and its exact-once receipt survive lost replies.
//!
//! Each round claims up to one S3 `DeleteObjects` request's worth of due
//! purges and names them all in that request. Only a key the bucket confirmed
//! clears its Postgres row; a key listed under the reply's `<Errors>`, or every
//! key of a request that failed whole, stays claimed and is due again one
//! maintenance period later.

use crate::{
    Error, Result,
    durable_task::{
        DurableTaskRefusal, DurableTasks,
        storage::{DELETE_OBJECTS_KEYS, R2CheckpointStore, StorageSession},
        transaction,
    },
    error::query,
};
use af_core::id::Uuid7;
use std::collections::BTreeMap;

/// What the purge pass logs for an attempt it leaves for later.
const EVENT_DEFERRED: &str = "dt_storage_purge_deferred";

#[derive(sqlx::FromRow)]
struct Purge {
    #[sqlx(rename = "checkpoint_object_id")]
    object_id: Uuid7,
    workspace_id: Uuid7,
    bucket_reference: String,
}

/// Purges up to the policy's batch of due objects; how many completed and
/// how many were deferred. Opens the vault/object-store session lazily ONLY
/// after claiming non-empty due purges, so idle passes touch zero secrets.
pub(super) async fn run(tasks: &DurableTasks, storage: &R2CheckpointStore) -> Result<(u64, u64)> {
    let mut session: Option<StorageSession<'_>> = None;
    let (mut completed, mut deferred, mut attempted) = (0, 0, 0_i64);
    let batch = tasks.times().gc_batch();
    let request = i64::try_from(DELETE_OBJECTS_KEYS).unwrap_or(i64::MAX);
    while attempted < batch {
        let purges = claim(tasks, (batch - attempted).min(request)).await?;
        if purges.is_empty() {
            break;
        }
        attempted +=
            i64::try_from(purges.len()).map_err(|_overflow| DurableTaskRefusal::LimitExhausted)?;
        let (ours, foreign): (Vec<_>, Vec<_>) = purges
            .into_iter()
            .partition(|purge| purge.bucket_reference == storage.bucket_reference());
        for purge in &foreign {
            defer(
                &mut deferred,
                &purge.object_id,
                &DurableTaskRefusal::StorageUnavailable.into(),
            );
        }
        if !ours.is_empty() {
            let active = match session.as_ref() {
                Some(active) => active,
                None => session.insert(storage.session().await?),
            };
            let deleted = delete(active, ours, &mut deferred).await;
            completed += acknowledge_all(tasks, deleted, &mut deferred).await;
        }
    }
    Ok((completed, deferred))
}

/// Deletes `purges` in one request; the confirmed ones, by workspace.
async fn delete(
    session: &StorageSession<'_>,
    purges: Vec<Purge>,
    deferred: &mut u64,
) -> BTreeMap<Uuid7, Vec<Uuid7>> {
    let mut deleted: BTreeMap<Uuid7, Vec<Uuid7>> = BTreeMap::new();
    if purges.is_empty() {
        return deleted;
    }
    let keys: Vec<(Uuid7, Uuid7)> = purges
        .into_iter()
        .map(|purge| (purge.workspace_id, purge.object_id))
        .collect();
    match session.delete_batch(&keys).await {
        Ok(outcomes) => {
            for ((workspace_id, object_id), outcome) in keys.into_iter().zip(outcomes) {
                match outcome {
                    Ok(()) => deleted.entry(workspace_id).or_default().push(object_id),
                    Err(error) => defer(deferred, &object_id, &error),
                }
            }
        }
        Err(error) => {
            for (_workspace_id, object_id) in &keys {
                defer(deferred, object_id, &error);
            }
        }
    }
    deleted
}

/// Clears each workspace's confirmed rows; how many cleared.
async fn acknowledge_all(
    tasks: &DurableTasks,
    deleted: BTreeMap<Uuid7, Vec<Uuid7>>,
    deferred: &mut u64,
) -> u64 {
    let mut completed = 0;
    for (workspace_id, object_ids) in deleted {
        match acknowledge(tasks, &workspace_id, &object_ids).await {
            Ok(()) => completed += u64::try_from(object_ids.len()).unwrap_or(u64::MAX),
            Err(error) => {
                for object_id in &object_ids {
                    defer(deferred, object_id, &error);
                }
            }
        }
    }
    completed
}

/// Counts and logs one purge left for a later pass.
fn defer(deferred: &mut u64, object_id: &Uuid7, error: &Error) {
    *deferred += 1;
    tracing::warn!(event = EVENT_DEFERRED, object_id = %object_id, error_code = %error.code());
}

async fn claim(tasks: &DurableTasks, limit: i64) -> Result<Vec<Purge>> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let purges = sqlx::query_as(include_str!("../sql/purge_claim.sql"))
        .bind(limit)
        .bind(super::CHECKPOINT_MAINTENANCE_PERIOD.as_secs_f64())
        .fetch_all(&mut **connection)
        .await
        .map_err(query("claim a request-sized due storage purge batch"))?;
    transaction::recycle(connection);
    Ok(purges)
}

async fn acknowledge(
    tasks: &DurableTasks,
    workspace_id: &Uuid7,
    object_ids: &[Uuid7],
) -> Result<()> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    // This order is shared with registration and verification.
    let _parent = super::lock(&mut tx, workspace_id).await?;
    sqlx::query(include_str!("../sql/purge_complete.sql"))
        .bind(workspace_id)
        .bind(object_ids)
        .execute(&mut *tx)
        .await
        .map_err(query("acknowledge remote storage deletion once"))?;
    tx.commit()
        .await
        .map_err(query("commit remote deletion receipt"))?;
    transaction::recycle(connection);
    Ok(())
}

#[cfg(all(test, feature = "test-util"))]
#[path = "purge_tests.rs"]
mod tests;
