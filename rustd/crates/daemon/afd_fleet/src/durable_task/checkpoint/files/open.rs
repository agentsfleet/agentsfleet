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

impl PreparedOpen {
    fn from_parts(
        plan: Plan,
        file: CheckpointFile,
        size: usize,
        objects: Vec<Object>,
    ) -> Result<Self> {
        let namespace = plan.namespace()?.into_owned();
        Ok(Self {
            workspace_id: plan.workspace_id,
            namespace,
            path: file.path,
            size,
            content: file.content,
            objects,
        })
    }
}

#[derive(Debug, sqlx::FromRow)]
struct ScopedObject {
    #[sqlx(flatten)]
    object: Object,
    needs_protect: bool,
}

pub(super) async fn open_file(
    tasks: &DurableTasks,
    caller: CheckpointFileCaller<'_>,
    durable_task_id: &Uuid7,
    path: &str,
) -> Result<CheckpointFileReader> {
    let storage = guard::storage(tasks)?.clone();
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let prepared = if let Some(prepared) =
        try_open_shared(tasks, &mut connection, caller, durable_task_id, path).await?
    {
        prepared
    } else {
        open_and_protect(tasks, &mut connection, caller, durable_task_id, path).await?
    };
    transaction::recycle(connection);
    finish_open(storage, prepared).await
}

fn hold_seconds(tasks: &DurableTasks) -> i32 {
    let link_secs = i32::try_from(LINK.as_secs()).unwrap_or(i32::MAX);
    tasks.times().orphan_seconds().saturating_add(link_secs)
}

async fn load_target(
    tasks: &DurableTasks,
    connection: &mut PgConnection,
    caller: CheckpointFileCaller<'_>,
    durable_task_id: &Uuid7,
    path: &str,
) -> Result<(Plan, CheckpointFile, usize)> {
    let (workspace_id, fleet_id) = resolve_caller(connection, caller).await?;
    let checkpoint_id = resolve_head(connection, &workspace_id, &fleet_id, durable_task_id)
        .await?
        .ok_or(DurableTaskRefusal::NotFound)?;
    let plan = load_ready_plan(connection, &checkpoint_id, durable_task_id).await?;
    let tree = manifest::resolve_cached(&tasks.manifest_cache, connection, &plan).await?;
    let Some(CheckpointEntry::File(file)) = tree.entries().get(path) else {
        return Err(DurableTaskRefusal::NotFound.into());
    };
    let size = usize::try_from(file.size)
        .map_err(|_overflow| DurableTaskRefusal::CheckpointIncompatible)?;
    Ok((plan, file.clone(), size))
}

async fn try_open_shared(
    tasks: &DurableTasks,
    connection: &mut PgConnection,
    caller: CheckpointFileCaller<'_>,
    durable_task_id: &Uuid7,
    path: &str,
) -> Result<Option<PreparedOpen>> {
    let mut tx = transaction::begin(connection).await?;
    let (plan, file, size) = load_target(tasks, &mut tx, caller, durable_task_id, path).await?;
    let unique_ids = unique_object_ids(&file)?;
    if unique_ids.is_empty() {
        verify_objects(&file, &unique_ids, &[])?;
        tx.commit()
            .await
            .map_err(query("commit durable task checkpoint file read custody"))?;
        return Ok(Some(PreparedOpen::from_parts(
            plan,
            file,
            size,
            Vec::new(),
        )?));
    }
    let (repository, scope_id) = plan.object_scope()?.columns();
    let rows: Vec<ScopedObject> = sqlx::query_as(include_str!("../sql/objects_scope_shared.sql"))
        .bind(&unique_ids)
        .bind(&plan.workspace_id)
        .bind(&plan.id)
        .bind(&plan.base_id)
        .bind(repository)
        .bind(scope_id)
        .bind(hold_seconds(tasks).div_euclid(2))
        .fetch_all(&mut *tx)
        .await
        .map_err(query("load durable task file checkpoint objects"))?;
    let needs_protect = rows.iter().any(|row| row.needs_protect);
    let objects: Vec<Object> = rows.into_iter().map(|row| row.object).collect();
    verify_objects(&file, &unique_ids, &objects)?;
    if needs_protect {
        tx.rollback()
            .await
            .map_err(query("release shared checkpoint file lock"))?;
        return Ok(None);
    }
    tx.commit()
        .await
        .map_err(query("commit durable task checkpoint file read custody"))?;
    Ok(Some(PreparedOpen::from_parts(plan, file, size, objects)?))
}

async fn open_and_protect(
    tasks: &DurableTasks,
    connection: &mut PgConnection,
    caller: CheckpointFileCaller<'_>,
    durable_task_id: &Uuid7,
    path: &str,
) -> Result<PreparedOpen> {
    let mut tx = transaction::begin(connection).await?;
    let (plan, file, size) = load_target(tasks, &mut tx, caller, durable_task_id, path).await?;
    let unique_ids = unique_object_ids(&file)?;
    let (repository, scope_id) = plan.object_scope()?.columns();
    let rows: Vec<Object> = sqlx::query_as(include_str!("../sql/objects_scope.sql"))
        .bind(&unique_ids)
        .bind(&plan.workspace_id)
        .bind(&plan.id)
        .bind(&plan.base_id)
        .bind(repository)
        .bind(scope_id)
        .fetch_all(&mut *tx)
        .await
        .map_err(query("load durable task file checkpoint objects"))?;
    verify_objects(&file, &unique_ids, &rows)?;
    let _checked_at = protect_objects(&mut tx, &unique_ids, hold_seconds(tasks), None).await?;
    tx.commit()
        .await
        .map_err(query("commit durable task checkpoint file read custody"))?;
    PreparedOpen::from_parts(plan, file, size, rows)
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
