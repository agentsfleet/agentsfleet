//! Freeze transfer authority under SQL locks, then sign outside them.

use super::{
    TurnCheckpointRefusal, TurnCheckpoints, TurnRun,
    files::FileOwner,
    guard, objects,
    signing::{self, Batch},
    transaction,
};
use crate::{
    Result,
    durable_task::checkpoint::{self, StoredObject},
    run::Runs,
};
use af_core::id::Uuid7;
use af_wire::{
    durable_task::{CheckpointTransferPurpose, CheckpointUpload},
    run::{CheckpointOperationId, TurnCheckpointRef, TurnCheckpointResponse},
};
use std::collections::BTreeMap;

/// The two transfer verbs: uploads freeze the ciphertext the runner will send,
/// and an authorization restores what is already stored.
pub(super) enum Transfer<'a> {
    Uploads(&'a [CheckpointUpload]),
    Authorize(CheckpointTransferPurpose, &'a [CheckpointOperationId]),
}

pub(super) async fn execute(
    store: &TurnCheckpoints,
    runs: &Runs,
    presented: TurnRun<'_>,
    reference: &TurnCheckpointRef,
    transfer: Transfer<'_>,
) -> Result<TurnCheckpointResponse> {
    let (purpose, ids) = match transfer {
        Transfer::Uploads(input) => (CheckpointTransferPurpose::Upload, upload_ids(input)?),
        // Nothing is read back: an authorization only ever restores.
        Transfer::Authorize(CheckpointTransferPurpose::Restore, object_ids) => (
            CheckpointTransferPurpose::Restore,
            objects::ids(object_ids)?,
        ),
        Transfer::Authorize(CheckpointTransferPurpose::Upload, _) => {
            return Err(TurnCheckpointRefusal::Incompatible.into());
        }
    };
    let mut connection = transaction::acquire(runs.pool()).await?;
    let mut custody = FileOwner::lock(runs, &mut connection, presented, reference, purpose).await?;
    let (registered, checked_at) = match transfer {
        Transfer::Uploads(input) => {
            let mut registered = objects::scoped(&mut custody, &ids).await?;
            let checked_at = freeze_and_protect(&mut custody, &ids, &mut registered, input).await?;
            (registered, checked_at)
        }
        Transfer::Authorize(_, _) => {
            let registered = objects::scoped(&mut custody, &ids).await?;
            let checked_at = objects::protect(&mut custody, &ids).await?;
            (registered, checked_at)
        }
    };
    let pin = custody.pin.wire();
    let batch = Batch {
        workspace: custody.owner.current.workspace_id.clone(),
        namespace: custody.namespace.clone(),
        checkpoint: custody.plan.id.clone(),
        writer: custody.plan.owner_run_id.clone(),
        fence: custody.plan.owner_fence,
        format: custody.plan.format_version,
        deadline: pin.expires_at.min(pin.operation_deadline),
        objects: registered,
    };
    custody.commit_checked(checked_at).await?;
    transaction::recycle(connection);
    let items = signing::issue(store.files()?, batch, purpose).await?;
    Ok(match purpose {
        CheckpointTransferPurpose::Upload => TurnCheckpointResponse::Uploads(items),
        CheckpointTransferPurpose::Restore => TurnCheckpointResponse::Authorized(items),
    })
}

fn upload_ids(input: &[CheckpointUpload]) -> Result<Vec<Uuid7>> {
    input
        .iter()
        .map(|object| guard::id(&CheckpointOperationId(object.object_id.clone())))
        .collect()
}

async fn freeze_and_protect(
    custody: &mut FileOwner<'_>,
    ids: &[Uuid7],
    objects: &mut [StoredObject],
    input: &[CheckpointUpload],
) -> Result<jiff::Timestamp> {
    let by_id: BTreeMap<_, _> = objects
        .iter()
        .map(|object| (object.id.as_str(), object))
        .collect();
    let mut values = Vec::with_capacity(input.len());
    for (id, descriptor) in ids.iter().zip(input) {
        let saved = by_id
            .get(descriptor.object_id.as_str())
            .ok_or(TurnCheckpointRefusal::Conflict)?;
        let length = i64::try_from(descriptor.ciphertext_length)
            .map_err(|_overflow| TurnCheckpointRefusal::Limit)?;
        if !saved.verified
            && !saved.belongs(
                &custody.plan.id,
                &custody.owner.current.id,
                custody.owner.current.fence,
            )
            // A compressed chunk stores in less than it was charged, never more.
            || length > saved.accounted_bytes
            || saved
                .ciphertext_digest
                .as_ref()
                .is_some_and(|digest| digest != &descriptor.ciphertext_sha256)
            || saved.ciphertext_length.is_some_and(|saved| saved != length)
        {
            return Err(TurnCheckpointRefusal::Conflict.into());
        }
        values.push(checkpoint::CiphertextDescriptor {
            id,
            digest: &descriptor.ciphertext_sha256,
            length,
        });
    }
    checkpoint::freeze_and_protect(
        &mut custody.owner.tx,
        &custody.owner.current.workspace_id,
        custody.owner.limits.orphan_seconds(),
        custody.pin.expires_at,
        &values,
        objects,
    )
    .await
}
