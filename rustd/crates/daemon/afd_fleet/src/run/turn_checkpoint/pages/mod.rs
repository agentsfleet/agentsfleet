//! Preallocated immutable pages bind safe file entries to verified scoped objects.

mod read;

pub(super) use read::{decode, read, selected_all};

use super::{
    TurnCheckpointRefusal, TurnRun,
    files::FileOwner,
    guard::{self, TurnRunGuard},
    objects,
    row::Plan,
    transaction,
};
use crate::{
    Result,
    durable_task::checkpoint::{self, StoredObject},
    run::Runs,
};
use af_core::id::Uuid7;
use af_wire::{
    durable_task::{CheckpointEntry, CheckpointPage, CheckpointTransferPurpose},
    run::{CheckpointOperationId, TurnCheckpointRef, TurnCheckpointResponse},
};
use std::collections::{BTreeMap, BTreeSet};

#[derive(sqlx::FromRow)]
pub(super) struct Page {
    #[sqlx(rename = "page_number")]
    pub ordinal: i32,
    pub digest: Option<String>,
    pub body: Option<Vec<u8>>,
}

/// One page a writer freezes: its preallocated identity, the digest it claims
/// and the contents that digest covers.
pub(super) struct Write<'a> {
    pub page_id: &'a CheckpointOperationId,
    pub digest: &'a str,
    pub contents: &'a CheckpointPage,
}

pub(super) async fn write(
    runs: &Runs,
    presented: TurnRun<'_>,
    checkpoint: &TurnCheckpointRef,
    page: &Write<'_>,
) -> Result<TurnCheckpointResponse> {
    let Write {
        page_id,
        digest,
        contents,
    } = *page;
    let id = guard::id(page_id)?;
    let body = encoded_page(contents, digest)?;
    let mut connection = transaction::acquire(runs.pool()).await?;
    let mut custody = FileOwner::lock(
        runs,
        &mut connection,
        presented,
        checkpoint,
        CheckpointTransferPurpose::Upload,
    )
    .await?;
    let checked_at = freeze_page(&mut custody, &id, digest, contents, &body).await?;
    custody.commit_checked(checked_at).await?;
    transaction::recycle(connection);
    Ok(TurnCheckpointResponse::PageWritten(contents.clone()))
}

async fn freeze_page(
    custody: &mut FileOwner<'_>,
    id: &Uuid7,
    digest: &str,
    contents: &CheckpointPage,
    body: &[u8],
) -> Result<jiff::Timestamp> {
    validate(
        &mut custody.owner,
        &custody.plan,
        contents,
        Stored::Uploaded,
    )
    .await?;
    if !custody.plan.page_ids.contains(id) {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    let expected_ordinal = i32::try_from(contents.page_number)
        .map_err(|_overflow| TurnCheckpointRefusal::Incompatible)?;
    let row = checkpoint::write_page(
        &mut custody.owner.tx,
        id,
        &custody.plan.id,
        None,
        digest,
        body,
        expected_ordinal,
    )
    .await?
    .ok_or(TurnCheckpointRefusal::Incompatible)?;
    let checked_at = row.checked_at;
    if !row.wrote {
        let saved = Page {
            ordinal: row.ordinal,
            digest: row.digest,
            body: row.body,
        };
        verify_replay(&saved, contents.page_number, digest, body)?;
    }
    Ok(checked_at)
}

fn verify_replay(saved: &Page, page_number: u32, digest: &str, body: &[u8]) -> Result<()> {
    if u32::try_from(saved.ordinal).ok() != Some(page_number) {
        return Err(TurnCheckpointRefusal::Incompatible.into());
    }
    if saved.digest.as_deref() != Some(digest)
        || saved
            .body
            .as_deref()
            .is_none_or(|stored| stored != body || saved_digest(stored) != digest)
    {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    Ok(())
}

pub(super) fn encoded_page(contents: &CheckpointPage, digest: &str) -> Result<Vec<u8>> {
    let body = serde_json::to_vec(contents).map_err(af_core::json::Unreadable::from)?;
    if af_core::etag::sha256_hex(&body) != digest {
        return Err(TurnCheckpointRefusal::Incompatible.into());
    }
    Ok(body)
}

fn saved_digest(body: &[u8]) -> String {
    af_core::etag::sha256_hex(body)
}

/// What a page's objects must already be when it is checked.
#[derive(Debug, Clone, Copy)]
pub(super) enum Stored {
    /// Verified, or frozen and uploaded by this plan: a page is written after
    /// its PUTs and before the commit records them accepted.
    Uploaded,
    /// Verified: the commit has recorded every upload it accepted.
    Verified,
}

pub(super) async fn validate(
    owner: &mut TurnRunGuard<'_>,
    plan: &Plan,
    page: &CheckpointPage,
    stored: Stored,
) -> Result<()> {
    let mut ids = BTreeSet::new();
    collect_objects(plan, page, &mut ids)?;
    let sizes = verify_objects(owner, plan, &ids, stored).await?;
    sizes_match(page, &sizes)
}

pub(super) fn collect_objects(
    plan: &Plan,
    page: &CheckpointPage,
    ids: &mut BTreeSet<Uuid7>,
) -> Result<()> {
    if !page.history_objects.is_empty()
        || page.entries.windows(2).any(|pair| {
            pair.first().map(CheckpointEntry::path) >= pair.get(1).map(CheckpointEntry::path)
        })
    {
        return Err(TurnCheckpointRefusal::Incompatible.into());
    }
    for entry in &page.entries {
        match entry {
            CheckpointEntry::File(file) => {
                for id in file.objects() {
                    ids.insert(
                        Uuid7::parse(id).map_err(super::root::invalid("turn object identity"))?,
                    );
                }
            }
            // A removal is applied over a parent; a full manifest has none.
            CheckpointEntry::Remove { .. } if plan.parent_id.is_none() => {
                return Err(TurnCheckpointRefusal::Incompatible.into());
            }
            CheckpointEntry::Remove { .. } | CheckpointEntry::Directory { .. } => {}
            CheckpointEntry::Symlink { path, target } => link(path, target)?,
        }
    }
    Ok(())
}

pub(super) async fn verify_objects(
    owner: &mut TurnRunGuard<'_>,
    plan: &Plan,
    ids: &BTreeSet<Uuid7>,
    stored: Stored,
) -> Result<BTreeMap<String, i64>> {
    let ids: Vec<_> = ids.iter().cloned().collect();
    let objects = objects::scoped_held(owner, plan, &ids).await?;
    let kept = |object: &StoredObject| match stored {
        Stored::Verified => object.verified,
        Stored::Uploaded => {
            object.verified
                || object.ciphertext_digest.is_some()
                    && object.belongs(&plan.id, &plan.owner_run_id, plan.owner_fence)
        }
    };
    if objects.iter().any(|object| {
        !kept(object)
            || object.kind != "file"
            || u32::try_from(object.format_version).ok() != Some(plan.format_version)
    }) {
        return Err(TurnCheckpointRefusal::Incompatible.into());
    }
    Ok(objects
        .into_iter()
        .map(|object| (object.id.to_string(), object.plaintext_size))
        .collect())
}

pub(super) fn sizes_match(page: &CheckpointPage, sizes: &BTreeMap<String, i64>) -> Result<()> {
    let size = |id: &str| u64::try_from(*sizes.get(id)?).ok();
    for entry in &page.entries {
        if let CheckpointEntry::File(file) = entry
            && !file.fits(size)
        {
            return Err(TurnCheckpointRefusal::Incompatible.into());
        }
    }
    Ok(())
}

fn link(path: &str, target: &str) -> Result<()> {
    let mut depth = path.split('/').count().saturating_sub(1);
    for part in target.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                depth = depth
                    .checked_sub(1)
                    .ok_or(TurnCheckpointRefusal::Incompatible)?;
            }
            _ => depth += 1,
        }
    }
    Ok(())
}
