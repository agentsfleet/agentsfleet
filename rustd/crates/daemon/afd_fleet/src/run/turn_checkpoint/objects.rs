//! The shared workspace storage lock and encrypted immutable chunks, with event-owned references.

use af_core::id::Uuid7;
use af_wire::{
    durable_task::{CheckpointPlaintext, CheckpointTransferPurpose},
    run::{TurnCheckpointRef, TurnCheckpointResponse},
};
use jiff_sqlx::ToSqlx as _;
use sqlx::types::Json;
use std::collections::{BTreeMap, BTreeSet};

use super::{
    TurnCheckpointRefusal, TurnCheckpoints, TurnRun, files::FileOwner, guard, transaction,
};
use crate::{
    Result,
    durable_task::{
        checkpoint::{self, StoredObject, lock_thread_storage},
        storage::{
            WorkspaceKey, recorded,
            registration::{self, NewObject, ObjectScope, Registration},
        },
    },
    error::query,
    run::{
        Runs,
        save_ceilings::{self, Oversize},
    },
};
use afd_api_wire::activity::SaveScope;

const FILE: &str = "file";

pub(super) async fn register(
    store: &TurnCheckpoints,
    runs: &Runs,
    presented: TurnRun<'_>,
    checkpoint: &TurnCheckpointRef,
    objects: &[CheckpointPlaintext],
) -> Result<TurnCheckpointResponse> {
    let storage = store.files()?;
    let mut connection = transaction::acquire(runs.pool()).await?;
    let mut custody = FileOwner::lock(
        runs,
        &mut connection,
        presented,
        checkpoint,
        CheckpointTransferPurpose::Upload,
    )
    .await?;
    let (items, checked_at) = match register_content(&mut custody, runs, storage, objects).await? {
        Ok(items) => items,
        Err(oversize) => {
            let told = save_ceilings::Saver {
                workspace: &custody.owner.current.workspace_id,
                fleet: &custody.owner.current.fleet_id,
                scope: SaveScope::Turn,
                task: None,
            }
            .refused(&mut custody.owner.tx, oversize)
            .await?;
            custody.commit().await?;
            transaction::recycle(connection);
            told.announce_on(&runs.streams()).await;
            return Err(TurnCheckpointRefusal::Limit.into());
        }
    };
    custody.commit_checked(checked_at).await?;
    transaction::recycle(connection);
    Ok(TurnCheckpointResponse::Objects(items))
}

async fn register_content(
    custody: &mut FileOwner<'_>,
    runs: &Runs,
    storage: &crate::durable_task::storage::R2CheckpointStore,
    objects: &[CheckpointPlaintext],
) -> Result<
    std::result::Result<
        (
            Vec<af_wire::durable_task::CheckpointObject>,
            jiff::Timestamp,
        ),
        Oversize,
    >,
> {
    let format = i32::try_from(custody.plan.format_version)
        .map_err(|_overflow| TurnCheckpointRefusal::Incompatible)?;
    let workspace = custody.owner.current.workspace_id.clone();
    let lane_key = custody.owner.current.fleet_id.as_str().to_owned();
    lock_thread_storage(&mut custody.owner.tx, &workspace, &lane_key).await?;
    let key = storage
        .keys()
        .for_save(&mut custody.owner.tx, &workspace)
        .await?;
    let content: Vec<_> = objects
        .iter()
        .map(|object| key.content(object, format))
        .collect();
    if content.iter().collect::<BTreeSet<_>>().len() != content.len()
        || objects.iter().any(|object| object.kind != FILE)
    {
        return Err(TurnCheckpointRefusal::Incompatible.into());
    }
    let turn_id = custody.owner.current.turn_id.clone();
    let object_scope = ObjectScope::Scope(&turn_id);
    checkpoint::supersede(
        &mut custody.owner.tx,
        (&workspace, object_scope),
        &content,
        (
            &custody.plan.id,
            &custody.owner.current.id,
            custody.owner.current.fence,
        ),
    )
    .await?;
    let mut registered = matching(custody, &content).await?;
    let scope = Registration {
        scope: object_scope,
        format,
        cipher: recorded(&custody.plan.cipher)?,
    };
    let new = missing(runs, storage, scope, (objects, &content), &registered)?;
    let ceiling = runs.limits().save_ceilings.of(SaveScope::Turn);
    let inserted = match reserve(custody, &new, (storage.bucket_reference(), ceiling)).await? {
        Ok(inserted) => inserted,
        Err(oversize) => return Ok(Err(oversize)),
    };
    registered.extend(inserted);
    let checked_at = protect_registered(custody, &registered).await?;
    let items = ordered(custody, storage, registered, &content, &key)?;
    Ok(Ok((items, checked_at)))
}

fn missing(
    runs: &Runs,
    storage: &crate::durable_task::storage::R2CheckpointStore,
    scope: Registration<'_>,
    (objects, content): (&[CheckpointPlaintext], &[String]),
    existing: &[StoredObject],
) -> Result<Vec<NewObject>> {
    let found: BTreeSet<_> = existing
        .iter()
        .map(|object| object.content_identity.as_str())
        .collect();
    objects
        .iter()
        .zip(content)
        .filter(|(_, content)| !found.contains(content.as_str()))
        .map(|(object, content)| {
            registration::prepare(runs, storage.keys(), scope, object, content)
        })
        .collect()
}

fn ordered(
    custody: &FileOwner<'_>,
    storage: &crate::durable_task::storage::R2CheckpointStore,
    registered: Vec<StoredObject>,
    content: &[String],
    key: &WorkspaceKey,
) -> Result<Vec<af_wire::durable_task::CheckpointObject>> {
    let mut by_content: BTreeMap<_, _> = registered
        .into_iter()
        .map(|object| (object.content_identity.clone(), object))
        .collect();
    let items = content
        .iter()
        .map(|content| {
            by_content
                .remove(content)
                .ok_or(TurnCheckpointRefusal::Incompatible)?
                .wire_scoped(
                    storage,
                    &custody.namespace,
                    (
                        &custody.plan.id,
                        &custody.owner.current.id,
                        custody.owner.current.fence,
                    ),
                    key,
                )
        })
        .collect::<Result<_>>()?;
    Ok(items)
}

async fn matching(custody: &mut FileOwner<'_>, content: &[String]) -> Result<Vec<StoredObject>> {
    sqlx::query_as(include_str!(
        "../../durable_task/checkpoint/sql/objects_content.sql"
    ))
    .bind(&custody.owner.current.workspace_id)
    .bind(None::<&str>)
    .bind(&custody.owner.current.turn_id)
    .bind(content)
    .fetch_all(&mut *custody.owner.tx)
    .await
    .map_err(query("hold matching event-owned content"))
}

async fn reserve(
    custody: &mut FileOwner<'_>,
    new: &[NewObject],
    (bucket, ceiling): (&str, u64),
) -> Result<std::result::Result<Vec<StoredObject>, Oversize>> {
    // Only the chunks the daemon must presign are charged; one the workspace
    // already stores costs this save nothing, however large.
    let bytes = new
        .iter()
        .try_fold(0_i64, |sum, object| sum.checked_add(object.accounted_bytes))
        .unwrap_or(i64::MAX);
    if let Some(oversize) = save_ceilings::past(custody.plan.uploaded_bytes, bytes, ceiling) {
        return Ok(Err(oversize));
    }
    if custody
        .plan
        .uploaded_bytes
        .checked_add(bytes)
        .is_none_or(|sum| sum > custody.plan.upload_budget_bytes)
    {
        return Err(TurnCheckpointRefusal::Limit.into());
    }
    if new.is_empty() {
        return Ok(Ok(Vec::new()));
    }
    let inserted: Vec<StoredObject> = sqlx::query_as(checkpoint::OBJECTS_INSERT_AND_BYTES)
        .bind(Json(new))
        .bind(&custody.owner.current.workspace_id)
        .bind(&custody.plan.id)
        .bind(&custody.owner.current.id)
        .bind(custody.owner.current.fence)
        .bind(bucket)
        .bind(custody.owner.limits.orphan_seconds())
        .bind(bytes)
        .fetch_all(&mut *custody.owner.tx)
        .await
        .map_err(query(
            "allocate encrypted turn chunks and account upload budget",
        ))?;
    Ok(Ok(inserted))
}

pub(super) async fn scoped(
    custody: &mut FileOwner<'_>,
    ids: &[Uuid7],
) -> Result<Vec<StoredObject>> {
    scoped_held(&mut custody.owner, &custody.plan, ids).await
}

#[derive(sqlx::FromRow)]
struct LockedObject {
    #[sqlx(flatten)]
    object: StoredObject,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    checked_at: jiff::Timestamp,
}

pub(super) async fn scoped_held(
    owner: &mut guard::TurnRunGuard<'_>,
    plan: &super::row::Plan,
    ids: &[Uuid7],
) -> Result<Vec<StoredObject>> {
    let rows: Vec<LockedObject> = if ids.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as(include_str!("sql/objects_scope.sql"))
            .bind(ids)
            .bind(&owner.current.workspace_id)
            .bind(&plan.id)
            .bind(&owner.current.turn_id)
            .fetch_all(&mut *owner.tx)
            .await
            .map_err(query("hold exact event-owned object scope"))?
    };
    if rows.len() != ids.len() {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    if let Some(first) = rows.first() {
        owner.check_live(first.checked_at)?;
    }
    Ok(rows.into_iter().map(|row| row.object).collect())
}

pub(super) async fn protect(custody: &mut FileOwner<'_>, ids: &[Uuid7]) -> Result<jiff::Timestamp> {
    let checked_at: jiff_sqlx::Timestamp = sqlx::query_scalar(include_str!(
        "../../durable_task/checkpoint/sql/objects_protect.sql"
    ))
    .bind(ids)
    .bind(custody.owner.limits.orphan_seconds().saturating_add(60))
    .bind(custody.pin.expires_at.to_sqlx())
    .fetch_one(&mut *custody.owner.tx)
    .await
    .map_err(query("retain turn objects beyond transfer custody"))?;
    Ok(checked_at.to_jiff())
}

pub(super) fn ids(ids: &[af_wire::run::CheckpointOperationId]) -> Result<Vec<Uuid7>> {
    let values = ids.iter().map(guard::id).collect::<Result<Vec<_>>>()?;
    if values.iter().collect::<BTreeSet<_>>().len() != values.len() {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    Ok(values)
}

async fn protect_registered(
    custody: &mut FileOwner<'_>,
    registered: &[StoredObject],
) -> Result<jiff::Timestamp> {
    let eligible: Vec<_> = registered
        .iter()
        .filter(|object| {
            object.verified
                || object.belongs(
                    &custody.plan.id,
                    &custody.owner.current.id,
                    custody.owner.current.fence,
                )
        })
        .map(|object| object.id.clone())
        .collect();
    let checked_at: jiff_sqlx::Timestamp =
        sqlx::query_scalar(include_str!("sql/refs_insert_and_protect.sql"))
            .bind(&custody.plan.id)
            .bind(&custody.owner.current.workspace_id)
            .bind(&eligible)
            .bind(custody.owner.limits.orphan_seconds().saturating_add(60))
            .bind(custody.pin.expires_at.to_sqlx())
            .fetch_one(&mut *custody.owner.tx)
            .await
            .map_err(query("protect scoped turn objects beyond transfer custody"))?;
    Ok(checked_at.to_jiff())
}
