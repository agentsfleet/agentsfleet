//! Object lookup, database-clock reclaim protection, and key custody for
//! verified checkpoint file downloads.

use std::collections::{BTreeMap, BTreeSet};

use af_core::id::Uuid7;
use af_wire::durable_task::{CheckpointContent, CheckpointEntry, CheckpointFile};
use sqlx::PgConnection;
use zeroize::Zeroizing;

use super::super::{LINK, guard, object_row::Object, protect_objects, row::Plan};
use super::manifest;
use super::stream::{CheckpointFileReader, SealedObject};
use super::{CheckpointFileCaller, load_ready_plan, resolve_caller, resolve_head};
use crate::{
    Result,
    durable_task::{
        DurableTaskRefusal, DurableTasks,
        storage::{Held, R2CheckpointStore},
        transaction,
    },
    error::query,
};

struct PreparedOpen {
    workspace_id: Uuid7,
    namespace: String,
    path: String,
    size: usize,
    content: CheckpointContent,
    objects: Vec<Object>,
}

pub(super) async fn open_file(
    tasks: &DurableTasks,
    caller: CheckpointFileCaller<'_>,
    durable_task_id: &Uuid7,
    path: &str,
) -> Result<CheckpointFileReader> {
    let storage = guard::storage(tasks)?.clone();
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let (workspace_id, fleet_id) = resolve_caller(&mut tx, caller).await?;
    let prepared = prepare_open_in_tx(
        tasks,
        &mut tx,
        &workspace_id,
        &fleet_id,
        durable_task_id,
        path,
    )
    .await?;
    tx.commit()
        .await
        .map_err(query("commit durable task checkpoint file read custody"))?;
    transaction::recycle(connection);
    finish_open(storage, prepared).await
}

async fn prepare_open_in_tx(
    tasks: &DurableTasks,
    connection: &mut PgConnection,
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    durable_task_id: &Uuid7,
    path: &str,
) -> Result<PreparedOpen> {
    let checkpoint_id = resolve_head(connection, workspace_id, fleet_id, durable_task_id)
        .await?
        .ok_or(DurableTaskRefusal::NotFound)?;
    let plan = load_ready_plan(connection, &checkpoint_id, durable_task_id).await?;
    let tree = manifest::resolve_cached(&tasks.manifest_cache, connection, &plan).await?;
    let Some(CheckpointEntry::File(file)) = tree.entries().get(path) else {
        return Err(DurableTaskRefusal::NotFound.into());
    };
    let size = usize::try_from(file.size)
        .map_err(|_overflow| DurableTaskRefusal::CheckpointIncompatible)?;
    let objects = load_and_protect_objects(tasks, connection, &plan, file).await?;
    let namespace = plan.namespace()?.into_owned();
    Ok(PreparedOpen {
        workspace_id: plan.workspace_id,
        namespace,
        path: file.path.clone(),
        size,
        content: file.content.clone(),
        objects,
    })
}

async fn load_and_protect_objects(
    tasks: &DurableTasks,
    connection: &mut PgConnection,
    plan: &Plan,
    file: &CheckpointFile,
) -> Result<Vec<Object>> {
    let unique_ids = unique_object_ids(file)?;
    if unique_ids.is_empty() {
        verify_objects(file, &unique_ids, &[])?;
        return Ok(Vec::new());
    }
    let (repository, scope_id) = plan.object_scope()?.columns();
    let rows: Vec<Object> = sqlx::query_as(include_str!("../sql/objects_scope.sql"))
        .bind(&unique_ids)
        .bind(&plan.workspace_id)
        .bind(&plan.id)
        .bind(&plan.base_id)
        .bind(repository)
        .bind(scope_id)
        .fetch_all(&mut *connection)
        .await
        .map_err(query("load durable task file checkpoint objects"))?;
    verify_objects(file, &unique_ids, &rows)?;
    let link_secs = i32::try_from(LINK.as_secs()).unwrap_or(i32::MAX);
    let hold_seconds = tasks.times().orphan_seconds().saturating_add(link_secs);
    let _checked_at = protect_objects(connection, &unique_ids, hold_seconds, None).await?;
    Ok(rows)
}

fn unique_object_ids(file: &CheckpointFile) -> Result<Vec<Uuid7>> {
    let mut ids = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in file.objects() {
        if seen.insert(raw.as_str()) {
            ids.push(
                Uuid7::parse(raw).map_err(|_invalid| DurableTaskRefusal::CheckpointIncompatible)?,
            );
        }
    }
    Ok(ids)
}

pub(super) fn verify_objects(
    file: &CheckpointFile,
    unique_ids: &[Uuid7],
    rows: &[Object],
) -> Result<()> {
    let expected_kind = file.tier.object_kind();
    if rows.len() != unique_ids.len()
        || rows
            .iter()
            .any(|o| !o.verified || o.tombstoned || o.kind != expected_kind)
    {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    let sizes: BTreeMap<&str, u64> = rows
        .iter()
        .map(|o| {
            u64::try_from(o.plaintext_size)
                .map(|s| (o.id.as_str(), s))
                .map_err(|_overflow| DurableTaskRefusal::CheckpointIncompatible)
        })
        .collect::<std::result::Result<_, _>>()?;
    if !file.fits(|id| sizes.get(id).copied()) {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    Ok(())
}

async fn finish_open(
    storage: R2CheckpointStore,
    prepared: PreparedOpen,
) -> Result<CheckpointFileReader> {
    let mut described = BTreeMap::new();
    if !prepared.objects.is_empty() {
        let Held::Usable(key) = storage.keys().held(&prepared.workspace_id).await? else {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        };
        let wire_key = Zeroizing::new(key.wire());
        for object in prepared.objects {
            if !object.sealed_under(&key) {
                return Err(DurableTaskRefusal::CheckpointIncompatible.into());
            }
            let mut wire = object.described(&storage, &prepared.namespace)?;
            wire.data_key = Some(wire_key.as_str().to_owned());
            described.insert(wire.object_id.clone(), SealedObject(wire));
        }
    }
    Ok(CheckpointFileReader::new(
        prepared.path,
        prepared.size,
        prepared.workspace_id,
        prepared.content,
        described,
        storage,
    ))
}
