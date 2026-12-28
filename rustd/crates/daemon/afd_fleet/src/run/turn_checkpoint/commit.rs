//! Accepted uploads, encrypted root, exact folded prefix and the event head
//! publish atomically.

use af_core::id::Uuid7;
use af_wire::protocol::MESSAGE_BYTES_MAX;
use af_wire::run::{
    CheckpointOperationId, FoldRef, TurnCheckpointRef, TurnCheckpointResponse, TurnCheckpointSaved,
    TurnPrivateRoot,
};

use super::{
    TurnCheckpointRefusal, TurnCheckpoints, TurnRun, allocation, folds,
    guard::{self, TurnRunGuard},
    pins, root,
    row::Plan,
    transaction,
};
use crate::{Result, durable_task::checkpoint, error::query, run::Runs};
use afd_api_wire::activity::{FleetActivity, SAVE_REFUSED_FOR_SIZE, SAVE_RESUMED, SaveScope};
use afd_turns::view::activity::{EVENT_TYPE_ACTIVITY, record_on};

// Correlation IDs, tagged answer and run metadata have a fixed bounded envelope.
const READ_ENVELOPE_BYTES: usize = 2048;

pub(super) async fn publish(
    store: &TurnCheckpoints,
    runs: &Runs,
    run: TurnRun<'_>,
    checkpoint: &TurnCheckpointRef,
    body: &Publication<'_>,
) -> Result<TurnCheckpointResponse> {
    let mut connection = transaction::acquire(runs.pool()).await?;
    let mut owner = TurnRunGuard::lock(runs, &mut connection, run).await?;
    let head = allocation::head(&mut owner).await?;
    let mut plan = Plan::load(&mut owner, &guard::id(&checkpoint.checkpoint_id)?).await?;
    let pin = pins::exact(&mut owner, checkpoint).await?;
    validate(&owner, &plan, &pin, body.root, body.folds)?;
    if plan.ready {
        if plan.manifest_root.as_deref() != Some(body.manifest) || plan.folds()? != body.folds {
            return Err(TurnCheckpointRefusal::Conflict.into());
        }
        owner.check_live(pin.checked_at)?;
        let response = TurnCheckpointResponse::Committed(Box::new(plan.descriptor(&owner)?));
        owner.commit_checked().await?;
        transaction::recycle(connection);
        return Ok(response);
    }
    let save_refusal_open = pending(store, &mut owner, &plan, &pin, head, body).await?;
    plan.manifest_root = Some(body.manifest.to_owned());
    let response = TurnCheckpointResponse::Committed(Box::new(plan.descriptor(&owner)?));
    if save_refusal_open {
        let told = record_on(
            &mut owner.tx,
            &owner.current.workspace_id,
            &owner.current.fleet_id,
            FleetActivity::SaveResumed {
                scope: SaveScope::Turn,
                durable_task_id: None,
            },
        )
        .await
        .map_err(query("record a save resumed after a refusal for size"))?;
        owner.commit().await?;
        transaction::recycle(connection);
        told.announce_on(&runs.streams()).await;
    } else {
        owner.commit_checked().await?;
        transaction::recycle(connection);
    }
    Ok(response)
}

async fn manifest(owner: &mut TurnRunGuard<'_>, plan: &Plan, body: &Publication<'_>) -> Result<()> {
    if plan.has_workspace {
        accept(owner, plan, body.uploaded).await?;
        return super::manifest::validate(owner, plan, body.manifest).await;
    }
    let digest = body.manifest;
    let empty = af_crypto::checkpoint_digest::manifest_root(std::iter::empty::<(&str, &str)>());
    if !plan.page_ids.is_empty() || digest != empty || !body.uploaded.is_empty() {
        return Err(TurnCheckpointRefusal::Incompatible.into());
    }
    Ok(())
}

/// Records the uploads the runner saw accepted, under the workspace's storage
/// lock, before the manifest proves every object it names verified.
async fn accept(
    owner: &mut TurnRunGuard<'_>,
    plan: &Plan,
    uploaded: &[CheckpointOperationId],
) -> Result<()> {
    let uploaded = super::objects::ids(uploaded)?;
    let workspace = owner.current.workspace_id.clone();
    let lane_key = owner.current.fleet_id.as_str().to_owned();
    checkpoint::lock_thread_storage(&mut owner.tx, &workspace, &lane_key).await?;
    checkpoint::accept(
        &mut owner.tx,
        &workspace,
        (&plan.id, &plan.owner_run_id, plan.owner_fence),
        &uploaded,
    )
    .await
}

async fn readable(
    owner: &mut TurnRunGuard<'_>,
    plan: &Plan,
    pin: &pins::Pin,
    root: &TurnPrivateRoot,
    (manifest, folds): (&str, &[FoldRef]),
) -> Result<()> {
    let chain = super::restore::chain(owner, plan).await?;
    let descriptor = af_wire::run::TurnResume {
        checkpoint_id: CheckpointOperationId(plan.id.as_str().to_owned()),
        generation: plan.generation,
        format_version: plan.format_version,
        scope: plan.scope(owner)?,
        manifest_root: manifest.to_owned(),
        history_digest: plan
            .history_digest
            .clone()
            .ok_or(TurnCheckpointRefusal::Incompatible)?,
    };
    let response = TurnCheckpointResponse::Read(Box::new(TurnCheckpointSaved {
        descriptor,
        pin: pin.wire(),
        page_ids: plan
            .page_ids
            .iter()
            .map(|id| CheckpointOperationId(id.as_str().to_owned()))
            .collect(),
        chain,
        root: root.clone(),
        folds: folds.to_vec(),
    }));
    if !af_validate::serialized_within(&response, MESSAGE_BYTES_MAX - READ_ENVELOPE_BYTES) {
        return Err(TurnCheckpointRefusal::Limit.into());
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Published {
    committed_count: i64,
    swapped_count: i64,
    released_count: i64,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    checked_at: jiff::Timestamp,
    save_refusal_open: bool,
}

impl Published {
    fn verify_applied(&self) -> Result<()> {
        if self.committed_count == 1 && self.swapped_count == 1 && self.released_count == 1 {
            Ok(())
        } else {
            Err(TurnCheckpointRefusal::Conflict.into())
        }
    }
}

async fn write_and_publish(
    owner: &mut TurnRunGuard<'_>,
    plan: &Plan,
    pin: &pins::Pin,
    sealed: &root::Sealed,
    manifest: &str,
    covered: (&[Uuid7], &[FoldRef]),
) -> Result<Published> {
    let sequences: Vec<_> = covered.1.iter().map(|fold| fold.sequence).collect();
    sqlx::query_as(include_str!("sql/publish.sql"))
        .bind(&plan.id)
        .bind(manifest)
        .bind(covered.0)
        .bind(sequences)
        .bind(sealed.nonce.as_slice())
        .bind(&sealed.bytes)
        .bind(&owner.current.turn_id)
        .bind(&plan.expected_head_id)
        .bind(&pin.id)
        .bind(&owner.current.id)
        .bind(owner.current.fence)
        .bind(&owner.current.fleet_id)
        .bind(EVENT_TYPE_ACTIVITY)
        .bind(SAVE_REFUSED_FOR_SIZE)
        .bind(SAVE_RESUMED)
        .bind(SaveScope::Turn.as_str())
        .fetch_one(&mut *owner.tx)
        .await
        .map_err(query(
            "seal private turn root, swap head and release writer pin",
        ))
}

/// What one commit publishes: the private root, its manifest digest and the
/// folded prefix it covers.
pub(super) struct Publication<'a> {
    pub root: &'a TurnPrivateRoot,
    pub manifest: &'a str,
    pub folds: &'a [FoldRef],
    pub uploaded: &'a [CheckpointOperationId],
}

fn validate(
    owner: &TurnRunGuard<'_>,
    plan: &Plan,
    pin: &pins::Pin,
    bytes: &TurnPrivateRoot,
    covered: &[FoldRef],
) -> Result<()> {
    if !pin.belongs(owner, super::WRITER)
        || plan.owner_run_id != owner.current.id
        || plan.owner_fence != owner.current.fence
    {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    let scope = plan.scope(owner)?;
    root::validate(
        bytes,
        &scope,
        covered,
        Some((&owner.current.model, &owner.current.provider)),
    )?;
    if plan.history_digest.as_deref()
        != Some(af_core::etag::sha256_hex(bytes.history.as_bytes()).as_str())
    {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    Ok(())
}

async fn pending(
    store: &TurnCheckpoints,
    owner: &mut TurnRunGuard<'_>,
    plan: &Plan,
    pin: &pins::Pin,
    head: Option<Uuid7>,
    body: &Publication<'_>,
) -> Result<bool> {
    if plan.abandoned || head != plan.expected_head_id {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    custody_at(owner, plan, pin, pin.checked_at)?;
    manifest(owner, plan, body).await?;
    let writer = owner.current.id.clone();
    let fence = owner.current.fence;
    let ids = folds::validate(owner, body.folds, Some((&writer, fence))).await?;
    let sealed = root::seal(store, owner, plan, body.root).await?;
    readable(owner, plan, pin, body.root, (body.manifest, body.folds)).await?;
    let published =
        write_and_publish(owner, plan, pin, &sealed, body.manifest, (&ids, body.folds)).await?;
    published.verify_applied()?;
    custody_at(owner, plan, pin, published.checked_at)?;
    Ok(published.save_refusal_open)
}

fn custody_at(
    owner: &TurnRunGuard<'_>,
    plan: &Plan,
    pin: &pins::Pin,
    now: jiff::Timestamp,
) -> Result<()> {
    let now = owner.check_live(now)?;
    if !pin.live(now) || plan.expires_at <= now {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::Published;

    fn row(committed_count: i64, swapped_count: i64, released_count: i64) -> Published {
        Published {
            committed_count,
            swapped_count,
            released_count,
            checked_at: jiff::Timestamp::UNIX_EPOCH,
            save_refusal_open: false,
        }
    }

    #[test]
    fn verify_applied_requires_all_three_writes() -> crate::Result<()> {
        row(1, 1, 1).verify_applied()?;
        for bad in [row(0, 1, 1), row(1, 0, 1), row(1, 1, 0)] {
            assert!(
                bad.verify_applied()
                    .is_err_and(|err| err.code() == af_core::error_code::RUN_CHECKPOINT_CONFLICT)
            );
        }
        Ok(())
    }
}
