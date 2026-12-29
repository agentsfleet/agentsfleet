//! Exact descriptors and live reader pins precede prefix adoption under the replacement fence.

use af_wire::run::{
    CheckpointOperationId, TurnCheckpointRef, TurnCheckpointResponse, TurnCheckpointSaved,
    TurnResume,
};

use super::{
    TurnCheckpointRefusal, TurnCheckpoints, TurnRun, allocation, folds,
    guard::{self, TurnRunGuard},
    pins, root,
    row::Plan,
    transaction,
};
use crate::{Result, durable_task::checkpoint, run::Runs};
use af_wire::durable_task::CheckpointLink;

pub(super) async fn read(
    store: &TurnCheckpoints,
    runs: &Runs,
    run: TurnRun<'_>,
    operation: &CheckpointOperationId,
    descriptor: &TurnResume,
) -> Result<TurnCheckpointResponse> {
    let mut connection = transaction::acquire(runs.pool()).await?;
    let mut owner = TurnRunGuard::lock(runs, &mut connection, run).await?;
    let head = allocation::head(&mut owner).await?;
    let id = guard::id(&descriptor.checkpoint_id)?;
    let plan = Plan::load(&mut owner, &id).await?;
    if head.as_ref() != Some(&id) || plan.descriptor(&owner)? != *descriptor {
        return Err(TurnCheckpointRefusal::Incompatible.into());
    }
    let bytes = root::open(store, &mut owner, &plan).await?;
    let covered = plan.folds()?;
    root::validate(&bytes, &plan.scope(&owner)?, &covered, None)?;
    folds::validate(&mut owner, &covered, None).await?;
    let chain = chain(&mut owner, &plan).await?;
    let pin = pins::reader(runs, &mut owner, &plan.id, &guard::id(operation)?).await?;
    let response = TurnCheckpointResponse::Read(Box::new(TurnCheckpointSaved {
        descriptor: descriptor.clone(),
        pin: pin.wire(),
        page_ids: plan
            .page_ids
            .iter()
            .map(|id| CheckpointOperationId(id.as_str().to_owned()))
            .collect(),
        chain,
        root: bytes,
        folds: covered,
    }));
    owner.commit_checked().await?;
    transaction::recycle(connection);
    Ok(response)
}

/// The generations `plan`'s pages are a delta through, full first.
pub(super) async fn chain(
    owner: &mut TurnRunGuard<'_>,
    plan: &Plan,
) -> Result<Vec<CheckpointLink>> {
    if plan.parent_id.is_none() {
        return Ok(Vec::new());
    }
    checkpoint::chain::links(&mut owner.tx, &plan.id)
        .await?
        .ok_or_else(|| TurnCheckpointRefusal::Incompatible.into())
}

pub(super) async fn adopt(
    runs: &Runs,
    run: TurnRun<'_>,
    checkpoint: &TurnCheckpointRef,
) -> Result<TurnCheckpointResponse> {
    let mut connection = transaction::acquire(runs.pool()).await?;
    let mut owner = TurnRunGuard::lock(runs, &mut connection, run).await?;
    let head = allocation::head(&mut owner).await?;
    let plan = Plan::load(&mut owner, &guard::id(&checkpoint.checkpoint_id)?).await?;
    if head.as_ref() != Some(&plan.id) {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    let _descriptor = plan.descriptor(&owner)?;
    let pin = pins::exact(&mut owner, checkpoint).await?;
    if !pin.belongs(&owner, super::READER) || !pin.live(owner.check_live(pin.checked_at)?) {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    let (covered, after_folds) = folds::adopt(&mut owner, &plan).await?;
    if after_folds.is_some_and(|now| !pin.live(now)) {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    owner.commit_checked().await?;
    transaction::recycle(connection);
    Ok(TurnCheckpointResponse::Adopted(covered))
}
