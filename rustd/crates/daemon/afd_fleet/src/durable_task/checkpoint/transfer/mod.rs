//! Persist exact transfer authority, release SQL locks, then sign in parallel.

mod signing;

use signing::issue;

use super::{
    guard,
    object_row::Object,
    row::{Pin, Plan},
};
use crate::{
    Result,
    durable_task::{
        DurableTaskRefusal, DurableTaskRun, DurableTasks, execution, guard as durable_task_guard,
        row::sql_counter, transaction,
    },
    error::query,
};
use af_core::{clock, id::Uuid7};
use af_wire::durable_task::{
    CheckpointAuthorizationInput, CheckpointAuthorizations, CheckpointObjectsPage,
    CheckpointReadQuery, CheckpointTransferPurpose, CheckpointUploadsInput,
};
use jiff_sqlx::ToSqlx as _;
use serde::Serialize;
use sqlx::{PgConnection, types::Json};
use std::collections::BTreeSet;

struct Batch {
    plan: Plan,
    pin: Pin,
    objects: Vec<Object>,
}

#[derive(Serialize)]
struct Descriptor<'a> {
    id: &'a str,
    digest: &'a str,
    length: i64,
}

pub(in crate::durable_task) async fn uploads(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    checkpoint: &Uuid7,
    input: &garde::Valid<CheckpointUploadsInput>,
) -> Result<CheckpointObjectsPage> {
    let ids = input
        .objects
        .iter()
        .map(|object| durable_task_guard::wire(&object.object_id))
        .collect::<Result<Vec<_>>>()?;
    unique(&ids)?;
    let pin_id = durable_task_guard::wire(&input.pin_id)?;
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let (_owned, plan, pin) = guard::owned(
        &mut tx,
        run,
        &input.durable_task,
        checkpoint,
        &pin_id,
        CheckpointTransferPurpose::Upload,
    )
    .await?;
    let objects = scoped(&mut tx, &plan, &ids).await?;
    let mut descriptors = Vec::with_capacity(input.objects.len());
    for input in &input.objects {
        let object = objects
            .iter()
            .find(|object| object.id == input.object_id)
            .ok_or(DurableTaskRefusal::NotFound)?;
        let length = sql_counter(input.ciphertext_length, "ciphertext length")?;
        if object.tombstoned
            || !object.own(&plan) && !object.verified
            // A compressed chunk stores in less than it was charged, never more.
            || length > object.accounted_bytes
            || object
                .ciphertext_digest
                .as_ref()
                .is_some_and(|digest| digest != &input.ciphertext_sha256)
            || object
                .ciphertext_length
                .is_some_and(|saved| saved != length)
        {
            return Err(DurableTaskRefusal::ReplayConflict.into());
        }
        descriptors.push(Descriptor {
            id: &input.object_id,
            digest: &input.ciphertext_sha256,
            length,
        });
    }
    sqlx::query(super::DESCRIPTORS)
        .bind(Json(&descriptors))
        .bind(&plan.workspace_id)
        .execute(&mut *tx)
        .await
        .map_err(query(
            "freeze complete ciphertext descriptors before URL exposure",
        ))?;
    let objects = scoped(&mut tx, &plan, &ids).await?;
    protect(&mut tx, &ids, &pin, tasks.times().orphan_seconds()).await?;
    tx.commit()
        .await
        .map_err(query("commit immutable create-only upload authority"))?;
    transaction::recycle(connection);
    let objects = issue(
        tasks,
        Batch { plan, pin, objects },
        CheckpointTransferPurpose::Upload,
    )
    .await?;
    Ok(CheckpointObjectsPage {
        items: objects,
        next_cursor: None,
    })
}

pub(in crate::durable_task) async fn authorize(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    checkpoint: &Uuid7,
    input: &garde::Valid<CheckpointAuthorizationInput>,
) -> Result<CheckpointAuthorizations> {
    let object_ids = input
        .object_ids
        .iter()
        .map(|id| durable_task_guard::wire(id))
        .collect::<Result<Vec<_>>>()?;
    unique(&object_ids)?;
    // An upload's links come from `uploads` alone, and nothing is read back:
    // an authorization only ever restores.
    if input.purpose != CheckpointTransferPurpose::Restore {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let (plan, pin) = if let Some(pin) = &input.pin_id {
        let (_owned, plan, pin) = guard::owned(
            &mut tx,
            run,
            &input.durable_task,
            checkpoint,
            &durable_task_guard::id(pin, "pin_id")?,
            input.purpose,
        )
        .await?;
        (plan, pin)
    } else {
        if !input.object_ids.is_empty() {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
        let owned = execution::load(&mut tx, run, &input.durable_task).await?;
        let plan = Plan::load(
            &mut tx,
            checkpoint,
            owned
                .current
                .durable_task_id
                .as_ref()
                .ok_or(DurableTaskRefusal::NotFound)?,
        )
        .await?;
        plan.compatible(&owned, CheckpointTransferPurpose::Restore)?;
        let pin = super::pins::insert(tasks, &mut tx, &owned, &plan, run, "reader").await?;
        (plan, pin)
    };
    let objects = scoped(&mut tx, &plan, &object_ids).await?;
    if objects.iter().any(|object| !object.verified) {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    protect(&mut tx, &object_ids, &pin, tasks.times().orphan_seconds()).await?;
    let response = plan.wire(&pin, false)?;
    tx.commit()
        .await
        .map_err(query("commit scoped transfer refresh or restore bootstrap"))?;
    transaction::recycle(connection);
    let objects = issue(tasks, Batch { plan, pin, objects }, input.purpose).await?;
    Ok(CheckpointAuthorizations {
        plan: response,
        objects,
    })
}

pub(in crate::durable_task) async fn list(
    tasks: &DurableTasks,
    run: DurableTaskRun<'_>,
    checkpoint: &Uuid7,
    input: &garde::Valid<CheckpointReadQuery>,
) -> Result<CheckpointObjectsPage> {
    let mut connection = transaction::acquire(tasks.runs.pool()).await?;
    let mut tx = transaction::begin(&mut connection).await?;
    let owned = super::page::read_authority(&mut tx, run, checkpoint, &input.pin_id).await?;
    let (_current, plan, pin) = owned;
    let after: Option<Uuid7> = input
        .starting_after
        .as_deref()
        .map(|id| durable_task_guard::id(id, "starting_after"))
        .transpose()?;
    let page_size = tasks.times().restore_page_size.max(1);
    let page_limit = i64::try_from(page_size)
        .unwrap_or(i64::MAX - 1)
        .saturating_add(1);
    let mut ids: Vec<Uuid7> = sqlx::query_scalar(include_str!("../sql/object_ids.sql"))
        .bind(&plan.id)
        .bind(&plan.base_id)
        .bind(&plan.workspace_id)
        .bind(&after)
        .bind(page_limit)
        .fetch_all(&mut *tx)
        .await
        .map_err(query("page the scoped restore object set"))?;
    let more = ids.len() > page_size;
    if more {
        ids.pop();
    }
    let next_cursor = more.then(|| ids.last().cloned()).flatten();
    let objects = scoped(&mut tx, &plan, &ids).await?;
    if objects.iter().any(|object| !object.verified) {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    protect(&mut tx, &ids, &pin, tasks.times().orphan_seconds()).await?;
    tx.commit()
        .await
        .map_err(query("commit bounded restore transfer authority"))?;
    transaction::recycle(connection);
    let items = issue(
        tasks,
        Batch { plan, pin, objects },
        CheckpointTransferPurpose::Restore,
    )
    .await?;
    Ok(CheckpointObjectsPage {
        items,
        next_cursor: next_cursor.map(String::from),
    })
}

pub(super) async fn scoped(
    connection: &mut PgConnection,
    plan: &Plan,
    ids: &[Uuid7],
) -> Result<Vec<Object>> {
    let (repository, scope_id) = plan.object_scope()?.columns();
    let objects: Vec<Object> = sqlx::query_as(include_str!("../sql/objects_scope.sql"))
        .bind(ids)
        .bind(&plan.workspace_id)
        .bind(&plan.id)
        .bind(&plan.base_id)
        .bind(repository)
        .bind(scope_id)
        .fetch_all(connection)
        .await
        .map_err(query("lock exact checkpoint/base object scope"))?;
    if objects.len() != ids.len() {
        return Err(DurableTaskRefusal::NotFound.into());
    }
    Ok(objects)
}

pub(super) async fn protect(
    connection: &mut PgConnection,
    ids: &[Uuid7],
    pin: &Pin,
    orphan_seconds: i32,
) -> Result<()> {
    sqlx::query(include_str!("../sql/objects_protect.sql"))
        .bind(ids)
        .bind(orphan_seconds.saturating_add(60))
        .bind(pin.expires_at.to_sqlx())
        .execute(connection)
        .await
        .map_err(query(
            "retain objects beyond all admitted URLs and in-flight requests",
        ))?;
    if pin.expires_at <= clock::now() || pin.operation_deadline <= clock::now() {
        return Err(DurableTaskRefusal::StaleState.into());
    }
    Ok(())
}

fn unique(ids: &[Uuid7]) -> Result<()> {
    if ids.iter().collect::<BTreeSet<_>>().len() != ids.len() {
        return Err(DurableTaskRefusal::ReplayConflict.into());
    }
    Ok(())
}
