//! One workspace storage lock and bounded set operations arbitrate upload owners.

use super::{
    guard, lock_thread_storage,
    object_row::Object,
    row::{Pin, Plan},
    tier_bytes::Budget,
};
use crate::durable_task::storage::registration::{self, NewObject, Registration};
use crate::durable_task::storage::{R2CheckpointStore, WorkspaceKey, recorded};
use crate::run::save_ceilings::{Oversize, Saver};
use crate::{
    Result,
    durable_task::{
        DurableTaskRefusal, DurableTaskRun, DurableTasks, execution, guard as durable_task_guard,
        transaction,
    },
    error::query,
};
use af_core::id::Uuid7;
use af_wire::durable_task::{
    CheckpointMode, CheckpointObjectsInput, CheckpointObjectsPage, CheckpointPlaintext,
    CheckpointTransferPurpose,
};
use afd_api_wire::activity::SaveScope;
use afd_turns::view::activity::Announcement;
use jiff_sqlx::ToSqlx as _;
use sqlx::{PgConnection, Postgres, Transaction};
use std::collections::{BTreeMap, BTreeSet};

pub(in crate::durable_task) async fn register(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    checkpoint: &Uuid7,
    input: &garde::Valid<CheckpointObjectsInput>,
) -> Result<CheckpointObjectsPage> {
    let storage = guard::storage(tasks)?;
    let pin = durable_task_guard::id(&input.pin_id, "pin_id")?;
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let (owned, plan, pin) = guard::owned(
        &mut tx,
        run,
        &input.durable_task,
        checkpoint,
        &pin,
        CheckpointTransferPurpose::Upload,
    )
    .await?;
    let items = match registered(tasks, storage, &mut tx, &plan, &pin, input).await? {
        Ok(items) => items,
        Err(refusal) => {
            let told = match refusal {
                Some(oversize) => Some(refused(&mut tx, &owned, &plan, oversize).await?),
                None => None,
            };
            abandon(&mut tx, &plan, &pin).await?;
            tx.commit()
                .await
                .map_err(query("commit a save refused for its size"))?;
            transaction::recycle(connection);
            if let Some(told) = told {
                told.announce_on(&tasks.runs.streams()).await;
            }
            return Err(DurableTaskRefusal::LimitExhausted.into());
        }
    };
    tx.commit()
        .await
        .map_err(query("commit registered object ownership"))?;
    transaction::recycle(connection);
    Ok(CheckpointObjectsPage {
        items,
        next_cursor: None,
    })
}

async fn registered(
    tasks: &DurableTasks,
    storage: &R2CheckpointStore,
    connection: &mut Transaction<'_, Postgres>,
    plan: &Plan,
    pin: &Pin,
    input: &CheckpointObjectsInput,
) -> Result<std::result::Result<Vec<af_wire::durable_task::CheckpointObject>, Option<Oversize>>> {
    let (key, content, objects) = match allocate(tasks, storage, connection, plan, input).await? {
        Ok(allocated) => allocated,
        Err(refusal) => return Ok(Err(refusal)),
    };
    let eligible: Vec<_> = objects
        .iter()
        .filter(|object| object.verified || object.own(plan))
        .map(|object| object.id.clone())
        .collect();
    attach_and_protect(
        connection,
        plan,
        &eligible,
        pin,
        tasks.times().orphan_seconds(),
    )
    .await?;
    let mut by_content: BTreeMap<_, _> = objects
        .into_iter()
        .map(|object| (object.content_identity.clone(), object))
        .collect();
    input
        .objects
        .iter()
        .zip(&content)
        .map(|(descriptor, content)| {
            by_content.remove(content).map_or_else(
                || deferred_busy(plan, descriptor),
                |object| object.wire(storage, plan, &key),
            )
        })
        .collect::<Result<_>>()
        .map(Ok)
}

/// Placeholder for a brand-new descriptor skipped in a batch that already hit
/// another live writer's busy object, preventing AB/BA deadlocks across
/// concurrent saves.
fn deferred_busy(
    plan: &Plan,
    descriptor: &CheckpointPlaintext,
) -> Result<af_wire::durable_task::CheckpointObject> {
    Ok(af_wire::durable_task::CheckpointObject {
        object_id: plan.id.as_str().to_owned(),
        repository: plan.namespace()?.into_owned(),
        plaintext: descriptor.clone(),
        status: af_wire::durable_task::CheckpointObjectStatus::Busy,
        cipher: recorded(&plan.cipher)?,
        nonce: None,
        data_key: None,
        ciphertext_sha256: None,
        ciphertext_length: None,
        transfer: None,
    })
}

/// Records a save refused for its size on the caller's transaction.
async fn refused(
    connection: &mut PgConnection,
    owned: &execution::Owned,
    plan: &Plan,
    oversize: Oversize,
) -> Result<Announcement> {
    Saver {
        workspace: &owned.current.workspace_id,
        fleet: &owned.current.fleet_id,
        scope: scope(plan)?,
        task: owned.current.durable_task_id.as_ref(),
    }
    .refused(connection, oversize)
    .await
}

/// Abandons the plan a size refusal ends, and releases its writer pin, on the
/// caller's transaction. A task holds one pending capture, and the runner
/// saves again at its next boundary under a new operation: left pending, this
/// plan would refuse that one until its transfer window ended.
async fn abandon(connection: &mut PgConnection, plan: &Plan, pin: &Pin) -> Result<()> {
    sqlx::query(include_str!("../../run/turn_checkpoint/sql/abandon.sql"))
        .bind(&plan.id)
        .execute(&mut *connection)
        .await
        .map_err(query("abandon a capture refused for its size"))?;
    sqlx::query(include_str!("sql/pin_release.sql"))
        .bind(&pin.id)
        .bind(&plan.owner_run_id)
        .bind(plan.owner_fence)
        .execute(connection)
        .await
        .map_err(query("release the writer pin of a refused capture"))?;
    Ok(())
}

/// The ceiling a plan's mode names: a retained base or an increment.
pub(super) fn scope(plan: &Plan) -> Result<SaveScope> {
    Ok(match plan.mode()? {
        CheckpointMode::RetainBase => SaveScope::TaskBase,
        CheckpointMode::Incremental => SaveScope::TaskIncrement,
    })
}

async fn allocate(
    tasks: &DurableTasks,
    storage: &R2CheckpointStore,
    connection: &mut Transaction<'_, Postgres>,
    plan: &Plan,
    input: &CheckpointObjectsInput,
) -> Result<std::result::Result<(WorkspaceKey, Vec<String>, Vec<Object>), Option<Oversize>>> {
    lock_thread_storage(connection, &plan.workspace_id, &plan.lock_scope_key()).await?;
    let key = storage
        .keys()
        .for_save(connection, &plan.workspace_id)
        .await?;
    let content: Vec<_> = input
        .objects
        .iter()
        .map(|object| key.content(object, plan.format_version))
        .collect();
    if content.iter().collect::<BTreeSet<_>>().len() != content.len() {
        return Err(DurableTaskRefusal::ReplayConflict.into());
    }
    let scope = plan.object_scope()?;
    super::supersede(
        connection,
        (&plan.workspace_id, scope),
        &content,
        (&plan.id, &plan.owner_run_id, plan.owner_fence),
    )
    .await?;
    let mut existing = matching(connection, plan, &content).await?;
    let has_busy = existing
        .iter()
        .any(|object| !object.verified && !object.own(plan));
    if !has_busy {
        let new = missing(tasks, storage, plan, (&input.objects, &content), &existing)?;
        let inserted = match reserve(tasks, storage, connection, plan, &new).await? {
            Ok(inserted) => inserted,
            Err(oversize) => return Ok(Err(oversize)),
        };
        existing.extend(inserted);
    }
    Ok(Ok((key, content, existing)))
}

/// The registrations of the descriptors no stored object already holds.
fn missing(
    tasks: &DurableTasks,
    storage: &R2CheckpointStore,
    plan: &Plan,
    (descriptors, content): (&[CheckpointPlaintext], &[String]),
    existing: &[Object],
) -> Result<Vec<NewObject>> {
    let scope = plan.object_scope()?;
    let found: BTreeSet<_> = existing
        .iter()
        .map(|object| object.content_identity.as_str())
        .collect();
    descriptors
        .iter()
        .zip(content)
        .filter(|(_, content)| !found.contains(content.as_str()))
        .map(|(descriptor, content)| {
            registration::prepare(
                &tasks.runs,
                storage.keys(),
                Registration {
                    scope,
                    format: plan.format_version,
                    cipher: recorded(&plan.cipher)?,
                },
                descriptor,
                content,
            )
        })
        .collect()
}

async fn matching(
    connection: &mut PgConnection,
    plan: &Plan,
    content: &[String],
) -> Result<Vec<Object>> {
    let (repository, scope_id) = plan.object_scope()?.columns();
    sqlx::query_as(include_str!("sql/objects_content.sql"))
        .bind(&plan.workspace_id)
        .bind(repository)
        .bind(scope_id)
        .bind(content)
        .fetch_all(connection)
        .await
        .map_err(query("lock matching immutable content batch"))
}

async fn reserve(
    tasks: &DurableTasks,
    storage: &R2CheckpointStore,
    connection: &mut PgConnection,
    plan: &Plan,
    new: &[NewObject],
) -> Result<std::result::Result<Vec<Object>, Option<Oversize>>> {
    let new_bytes =
        match super::tier_bytes::check(tasks, connection, plan, scope(plan)?, new).await? {
            Budget::Fits(bytes) => bytes,
            Budget::RequiredOversize(oversize) => return Ok(Err(Some(oversize))),
            Budget::CacheLimitExhausted => return Ok(Err(None)),
        };
    if plan
        .uploaded_bytes
        .checked_add(new_bytes)
        .is_none_or(|bytes| bytes > plan.upload_budget_bytes)
    {
        return Err(DurableTaskRefusal::LimitExhausted.into());
    }
    if new.is_empty() {
        return Ok(Ok(Vec::new()));
    }
    let inserted = super::allocate_objects(
        connection,
        &plan.workspace_id,
        (&plan.id, &plan.owner_run_id, plan.owner_fence),
        storage.bucket_reference(),
        tasks.times().orphan_seconds(),
        new,
        new_bytes,
    )
    .await?;
    Ok(Ok(inserted))
}

pub(super) async fn attach_and_protect(
    connection: &mut PgConnection,
    plan: &Plan,
    objects: &[Uuid7],
    pin: &Pin,
    orphan_seconds: i32,
) -> Result<()> {
    let mode = plan.mode()?;
    let checked_at: jiff_sqlx::Timestamp =
        sqlx::query_scalar(include_str!("sql/objects_attach_and_protect.sql"))
            .bind(objects)
            .bind(&plan.workspace_id)
            .bind((mode == CheckpointMode::Incremental).then_some(&plan.id))
            .bind(
                (mode == CheckpointMode::RetainBase)
                    .then_some(plan.base_id.as_ref())
                    .flatten(),
            )
            .bind(orphan_seconds.saturating_add(60))
            .bind(pin.expires_at.to_sqlx())
            .fetch_one(connection)
            .await
            .map_err(query(
                "protect registered objects with owner-scoped references and retain custody",
            ))?;
    let checked_at = checked_at.to_jiff();
    if pin.expires_at <= checked_at || pin.operation_deadline <= checked_at {
        return Err(DurableTaskRefusal::StaleState.into());
    }
    Ok(())
}
