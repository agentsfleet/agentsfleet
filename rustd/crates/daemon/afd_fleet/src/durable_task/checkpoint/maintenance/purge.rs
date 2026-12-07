//! Idempotent remote DELETE and its exact-once receipt survive lost replies.

use crate::{
    Result,
    durable_task::{DurableTaskRefusal, DurableTasks, storage::R2CheckpointStore, transaction},
    error::query,
};
use af_core::id::Uuid7;
use futures_util::{StreamExt as _, stream};
use std::collections::BTreeMap;

#[derive(sqlx::FromRow)]
struct Purge {
    #[sqlx(rename = "checkpoint_object_id")]
    object_id: Uuid7,
    workspace_id: Uuid7,
    bucket_reference: String,
}

pub(super) async fn run(tasks: &DurableTasks, storage: &R2CheckpointStore) -> Result<(u64, u64)> {
    let session = storage.session().await?;
    let (mut completed, mut deferred, mut attempted) = (0, 0, 0_i64);
    let batch = tasks.times().gc_batch();
    let concurrency = tasks.times().purge_concurrency.max(1);
    let chunk = i64::try_from(concurrency).unwrap_or(i64::MAX);
    while attempted < batch {
        let purges = claim(tasks, (batch - attempted).min(chunk)).await?;
        if purges.is_empty() {
            break;
        }
        attempted +=
            i64::try_from(purges.len()).map_err(|_overflow| DurableTaskRefusal::LimitExhausted)?;
        let session = &session;
        let mut work = stream::iter(purges.into_iter().map(async |purge| {
            let result = async {
                if purge.bucket_reference != storage.bucket_reference() {
                    return Err(DurableTaskRefusal::StorageUnavailable.into());
                }
                session.delete(&purge.workspace_id, &purge.object_id).await
            }
            .await;
            (purge.workspace_id, purge.object_id, result)
        }))
        .buffer_unordered(concurrency);
        let mut deleted_by_workspace: BTreeMap<Uuid7, Vec<Uuid7>> = BTreeMap::new();
        while let Some((workspace_id, object_id, result)) = work.next().await {
            match result {
                Ok(()) => deleted_by_workspace
                    .entry(workspace_id)
                    .or_default()
                    .push(object_id),
                Err(error) => {
                    deferred += 1;
                    tracing::warn!(event = "dt_storage_purge_deferred", object_id = %object_id, error_code = %error.code());
                }
            }
        }
        for (workspace_id, object_ids) in deleted_by_workspace {
            match acknowledge(tasks, &workspace_id, &object_ids).await {
                Ok(()) => {
                    completed += u64::try_from(object_ids.len()).unwrap_or(u64::MAX);
                }
                Err(error) => {
                    for object_id in object_ids {
                        deferred += 1;
                        tracing::warn!(event = "dt_storage_purge_deferred", object_id = %object_id, error_code = %error.code());
                    }
                }
            }
        }
    }
    Ok((completed, deferred))
}

async fn claim(tasks: &DurableTasks, limit: i64) -> Result<Vec<Purge>> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let purges = sqlx::query_as(include_str!("../sql/purge_claim.sql"))
        .bind(limit)
        .bind(tasks.times().maintenance_period.as_secs_f64())
        .fetch_all(&mut **connection)
        .await
        .map_err(query("claim a worker-sized due storage purge batch"))?;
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
