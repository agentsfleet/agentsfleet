//! Preallocated immutable pages bind safe file entries to verified scoped objects.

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
    error::query,
    run::Runs,
};
use af_core::id::Uuid7;
use af_wire::{
    durable_task::{CheckpointEntry, CheckpointPage, CheckpointTransferPurpose},
    run::{CheckpointOperationId, TurnCheckpointRef, TurnCheckpointResponse},
};
use garde::Validate as _;
use std::collections::{BTreeMap, BTreeSet};

#[derive(sqlx::FromRow)]
pub(super) struct Page {
    #[sqlx(rename = "page_number")]
    pub ordinal: i32,
    pub digest: Option<String>,
    pub body: Option<Vec<u8>>,
}

#[derive(sqlx::FromRow)]
struct ReadPage {
    #[sqlx(flatten)]
    page: Page,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    checked_at: jiff::Timestamp,
}

#[derive(sqlx::FromRow)]
struct WrittenPage {
    #[sqlx(rename = "page_number")]
    ordinal: i32,
    digest: Option<String>,
    body: Option<Vec<u8>>,
    wrote: bool,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    checked_at: jiff::Timestamp,
}

#[derive(sqlx::FromRow)]
struct LockedPage {
    id: Uuid7,
    #[sqlx(rename = "page_number")]
    ordinal: i32,
    digest: Option<String>,
    body: Option<Vec<u8>>,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    checked_at: jiff::Timestamp,
}

impl LockedPage {
    fn into_pair(self) -> (Uuid7, Page) {
        (
            self.id,
            Page {
                ordinal: self.ordinal,
                digest: self.digest,
                body: self.body,
            },
        )
    }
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
    validate(
        &mut custody.owner,
        &custody.plan,
        contents,
        Stored::Uploaded,
    )
    .await?;
    if !custody.plan.page_ids.contains(&id) {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    let expected_ordinal = i32::try_from(contents.page_number)
        .map_err(|_overflow| TurnCheckpointRefusal::Incompatible)?;
    let row: WrittenPage = sqlx::query_as(include_str!("sql/page_write.sql"))
        .bind(id)
        .bind(&custody.plan.id)
        .bind(digest)
        .bind(&body)
        .bind(expected_ordinal)
        .fetch_optional(&mut *custody.owner.tx)
        .await
        .map_err(query("freeze an immutable turn manifest page"))?
        .ok_or(TurnCheckpointRefusal::Incompatible)?;
    if !row.wrote {
        if u32::try_from(row.ordinal).ok() != Some(contents.page_number) {
            return Err(TurnCheckpointRefusal::Incompatible.into());
        }
        if row.digest.as_deref() != Some(digest)
            || row
                .body
                .as_deref()
                .is_none_or(|saved| saved != body.as_slice() || saved_digest(saved) != digest)
        {
            return Err(TurnCheckpointRefusal::Conflict.into());
        }
    }
    custody.commit_checked(row.checked_at).await?;
    transaction::recycle(connection);
    Ok(TurnCheckpointResponse::PageWritten(contents.clone()))
}

pub(super) fn encoded_page(contents: &CheckpointPage, digest: &str) -> Result<Vec<u8>> {
    let body = serde_json::to_vec(contents).map_err(af_core::json::Unreadable::from)?;
    if af_core::etag::sha256_hex(&body) != digest {
        return Err(TurnCheckpointRefusal::Incompatible.into());
    }
    Ok(body)
}

pub(super) async fn read(
    runs: &Runs,
    presented: TurnRun<'_>,
    checkpoint: &TurnCheckpointRef,
    page_id: &CheckpointOperationId,
) -> Result<TurnCheckpointResponse> {
    let mut connection = transaction::acquire(runs.pool()).await?;
    let mut custody = FileOwner::lock(
        runs,
        &mut connection,
        presented,
        checkpoint,
        CheckpointTransferPurpose::Restore,
    )
    .await?;
    let id = guard::id(page_id)?;
    let (page, checked_at) = if custody.plan.page_ids.contains(&id) {
        selected(&mut custody.owner, &custody.plan, &id).await?
    } else {
        // A restore reads the pages of every generation its delta is
        // applied over under the one pin it holds.
        chained(&mut custody.owner, &custody.plan, &id).await?
    };
    let contents = decode(&page)?;
    custody.commit_checked(checked_at).await?;
    transaction::recycle(connection);
    Ok(TurnCheckpointResponse::PageRead(contents))
}

pub(super) async fn selected_all(
    owner: &mut TurnRunGuard<'_>,
    plan: &Plan,
) -> Result<Vec<(Uuid7, Page)>> {
    let rows: Vec<LockedPage> = if plan.page_ids.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as(include_str!("sql/pages_read.sql"))
            .bind(&plan.page_ids)
            .bind(&plan.id)
            .fetch_all(&mut *owner.tx)
            .await
            .map_err(query("hold scoped turn manifest pages"))?
    };
    if rows.len() != plan.page_ids.len() {
        return Err(TurnCheckpointRefusal::Incompatible.into());
    }
    if let Some(first) = rows.first() {
        owner.check_live(first.checked_at)?;
    }
    Ok(rows.into_iter().map(LockedPage::into_pair).collect())
}

async fn selected(
    owner: &mut TurnRunGuard<'_>,
    plan: &Plan,
    id: &Uuid7,
) -> Result<(Page, jiff::Timestamp)> {
    let row: ReadPage = sqlx::query_as(include_str!("sql/page_read.sql"))
        .bind(id)
        .bind(&plan.id)
        .fetch_optional(&mut *owner.tx)
        .await
        .map_err(query("hold a scoped turn manifest page"))?
        .ok_or(TurnCheckpointRefusal::Incompatible)?;
    Ok((row.page, row.checked_at))
}

/// Page `id` of a generation `plan`'s pages are a delta through.
async fn chained(
    owner: &mut TurnRunGuard<'_>,
    plan: &Plan,
    id: &Uuid7,
) -> Result<(Page, jiff::Timestamp)> {
    let row = checkpoint::chain::page(&mut owner.tx, &plan.id, id)
        .await?
        .ok_or(TurnCheckpointRefusal::Conflict)?;
    Ok((
        Page {
            ordinal: row.page.page_number,
            digest: row.page.digest,
            body: row.page.body,
        },
        row.checked_at,
    ))
}

fn saved_digest(body: &[u8]) -> String {
    af_core::etag::sha256_hex(body)
}

pub(super) fn decode(page: &Page) -> Result<CheckpointPage> {
    let body = page
        .body
        .as_deref()
        .ok_or(TurnCheckpointRefusal::Incompatible)?;
    if page.digest.as_deref() != Some(saved_digest(body).as_str()) {
        return Err(TurnCheckpointRefusal::Incompatible.into());
    }
    let contents: CheckpointPage =
        serde_json::from_slice(body).map_err(super::root::invalid("turn manifest page"))?;
    if u32::try_from(page.ordinal).ok() != Some(contents.page_number) {
        return Err(TurnCheckpointRefusal::Incompatible.into());
    }
    contents
        .validate()
        .map_err(super::root::invalid("turn manifest entries"))?;
    if !af_validate::serialized_within(&contents, af_wire::run::TURN_CHECKPOINT_PAGE_BYTES) {
        return Err(TurnCheckpointRefusal::Limit.into());
    }
    Ok(contents)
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
