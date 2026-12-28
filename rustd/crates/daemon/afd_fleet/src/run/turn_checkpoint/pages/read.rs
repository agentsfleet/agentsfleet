//! Scoped and chained reads and decoding of immutable turn checkpoint pages.

use af_core::id::Uuid7;
use af_wire::{
    durable_task::{CheckpointPage, CheckpointTransferPurpose},
    run::{CheckpointOperationId, TurnCheckpointRef, TurnCheckpointResponse},
};
use garde::Validate as _;

use super::super::{
    TurnCheckpointRefusal, TurnRun,
    files::FileOwner,
    guard::{self, TurnRunGuard},
    root,
    row::Plan,
    transaction,
};
use super::{Page, saved_digest};
use crate::{Result, durable_task::checkpoint, error::query, run::Runs};

#[derive(sqlx::FromRow)]
struct ReadPage {
    #[sqlx(flatten)]
    page: Page,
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

pub(in crate::run::turn_checkpoint) async fn read(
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

pub(in crate::run::turn_checkpoint) async fn selected_all(
    owner: &mut TurnRunGuard<'_>,
    plan: &Plan,
) -> Result<Vec<(Uuid7, Page)>> {
    let rows: Vec<LockedPage> = if plan.page_ids.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as(include_str!("../sql/pages_read.sql"))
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
    let row: ReadPage = sqlx::query_as(include_str!("../sql/page_read.sql"))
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

pub(in crate::run::turn_checkpoint) fn decode(page: &Page) -> Result<CheckpointPage> {
    let body = page
        .body
        .as_deref()
        .ok_or(TurnCheckpointRefusal::Incompatible)?;
    if page.digest.as_deref() != Some(saved_digest(body).as_str()) {
        return Err(TurnCheckpointRefusal::Incompatible.into());
    }
    let contents: CheckpointPage =
        serde_json::from_slice(body).map_err(root::invalid("turn manifest page"))?;
    if u32::try_from(page.ordinal).ok() != Some(contents.page_number) {
        return Err(TurnCheckpointRefusal::Incompatible.into());
    }
    contents
        .validate()
        .map_err(root::invalid("turn manifest entries"))?;
    if !af_validate::serialized_within(&contents, af_wire::run::TURN_CHECKPOINT_PAGE_BYTES) {
        return Err(TurnCheckpointRefusal::Limit.into());
    }
    Ok(contents)
}
