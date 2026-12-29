//! Head locking serializes retention and every monotonic generation allocation.

use af_core::id::Uuid7;
use af_wire::run::{TurnCheckpointBegin, TurnWorkspace};

use super::{
    TurnCheckpointRefusal,
    guard::{self, TurnRunGuard},
};
use crate::{Result, error::query, run::Runs};

#[derive(sqlx::FromRow)]
struct HeadRow {
    head_checkpoint_id: Option<Uuid7>,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    checked_at: jiff::Timestamp,
}

#[derive(sqlx::FromRow)]
struct AllocatedHead {
    generation: i64,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    checked_at: jiff::Timestamp,
}

pub(super) async fn initialize_head(owner: &mut TurnRunGuard<'_>) -> Result<Option<Uuid7>> {
    sqlx::query(include_str!("sql/head_insert.sql"))
        .bind(&owner.current.turn_id)
        .bind(&owner.current.fleet_id)
        .bind(&owner.current.workspace_id)
        .execute(&mut *owner.tx)
        .await
        .map_err(query("initialize event-owned recovery head"))?;
    head(owner).await
}

pub(super) async fn head(owner: &mut TurnRunGuard<'_>) -> Result<Option<Uuid7>> {
    let row: HeadRow = sqlx::query_as(include_str!("sql/head.sql"))
        .bind(&owner.current.turn_id)
        .fetch_one(&mut *owner.tx)
        .await
        .map_err(query("hold event-owned recovery head"))?;
    owner.check_live(row.checked_at)?;
    Ok(row.head_checkpoint_id)
}

pub(super) async fn room(owner: &mut TurnRunGuard<'_>, head: Option<&Uuid7>) -> Result<()> {
    sqlx::query(include_str!("sql/abandon_stale.sql"))
        .bind(&owner.current.turn_id)
        .bind(&owner.current.id)
        .bind(owner.current.fence)
        .execute(&mut *owner.tx)
        .await
        .map_err(query("abandon only obsolete turn capture owners"))?;
    let pending: Option<Uuid7> = sqlx::query_scalar(include_str!("sql/pending.sql"))
        .bind(&owner.current.turn_id)
        .fetch_optional(&mut *owner.tx)
        .await
        .map_err(query("prove one pending turn capture"))?;
    if pending.is_some() {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    let mut ready: i64 = sqlx::query_scalar(include_str!("sql/ready_count.sql"))
        .bind(&owner.current.turn_id)
        .bind(head)
        .fetch_one(&mut *owner.tx)
        .await
        .map_err(query("count retained ready turn generations"))?;
    // A chain a full manifest superseded is retired a generation at a time.
    while ready >= super::READY_GENERATIONS {
        let retired: Option<Uuid7> = sqlx::query_scalar(include_str!("sql/retire_ready.sql"))
            .bind(&owner.current.turn_id)
            .bind(head)
            .fetch_optional(&mut *owner.tx)
            .await
            .map_err(query("retire an unpinned non-head turn generation"))?;
        if retired.is_none() {
            return Err(TurnCheckpointRefusal::Limit.into());
        }
        ready -= 1;
    }
    Ok(())
}

pub(super) async fn create(
    runs: &Runs,
    owner: &mut TurnRunGuard<'_>,
    input: &TurnCheckpointBegin,
    (operation, digest): (&Uuid7, &str),
    cipher: af_wire::durable_task::CheckpointCipher,
) -> Result<Uuid7> {
    let expected = input.expected_head.as_ref().map(guard::id).transpose()?;
    let allocated: AllocatedHead = sqlx::query_as(include_str!("sql/head_allocate.sql"))
        .bind(&owner.current.turn_id)
        .bind(&expected)
        .bind(i64::MAX)
        .fetch_optional(&mut *owner.tx)
        .await
        .map_err(query("allocate next turn generation"))?
        .ok_or(TurnCheckpointRefusal::Limit)?;
    let now = owner.check_live(allocated.checked_at)?;
    let id = runs.entropy().uuid7(now)?;
    let pages = std::iter::repeat_with(|| runs.entropy().uuid7(now))
        .take(usize::try_from(input.page_count).map_err(|_overflow| TurnCheckpointRefusal::Limit)?)
        .collect::<std::result::Result<Vec<_>, _>>()?;
    let head = (allocated.generation, expected.as_ref());
    insert(owner, input, &id, head, &pages, cipher.into()).await?;
    sqlx::query(super::RECEIPT_INSERT)
        .bind(super::receipt_scope(
            &owner.current.workspace_id,
            &owner.current.turn_id,
        ))
        .bind(operation)
        .bind(digest)
        .bind(&id)
        .execute(&mut *owner.tx)
        .await
        .map_err(query("retain immutable turn allocation identity"))?;
    sqlx::query(crate::durable_task::sql::PAGES_ALLOCATE)
        .bind(&id)
        .bind(&pages)
        .execute(&mut *owner.tx)
        .await
        .map_err(query("allocate complete ordered turn manifest pages"))?;
    Ok(id)
}

async fn insert(
    owner: &mut TurnRunGuard<'_>,
    input: &TurnCheckpointBegin,
    id: &Uuid7,
    (generation, expected): (i64, Option<&Uuid7>),
    pages: &[Uuid7],
    cipher: &'static str,
) -> Result<()> {
    let (toolbox, sandbox) = match &input.workspace {
        TurnWorkspace::ApiOnly => (None, None),
        TurnWorkspace::Files {
            toolbox_digest,
            sandbox,
        } => (Some(toolbox_digest), Some(sandbox)),
    };
    let (engine, guest_agent) = crate::durable_task::checkpoint::sandbox::columns(sandbox);
    sqlx::query(include_str!("sql/plan_insert.sql"))
        .bind(id)
        .bind(&owner.current.turn_id)
        .bind(&owner.current.fleet_id)
        .bind(&owner.current.workspace_id)
        .bind(generation)
        .bind(expected)
        .bind(&owner.current.id)
        .bind(owner.current.fence)
        .bind(
            i32::try_from(input.format_version)
                .map_err(|_overflow| TurnCheckpointRefusal::Incompatible)?,
        )
        .bind(toolbox)
        .bind(pages)
        .bind(i64::try_from(input.new_bytes).map_err(|_overflow| TurnCheckpointRefusal::Limit)?)
        .bind(i64::try_from(input.logical_bytes).map_err(|_overflow| TurnCheckpointRefusal::Limit)?)
        .bind(i32::try_from(input.entry_count).map_err(|_overflow| TurnCheckpointRefusal::Limit)?)
        .bind(&input.history_digest)
        .bind(owner.limits.transfer_seconds())
        .bind(cipher)
        .bind(input.parent.as_ref().map(guard::id).transpose()?)
        .bind(engine)
        .bind(guest_agent)
        .execute(&mut *owner.tx)
        .await
        .map_err(query("persist complete turn capture plan"))?;
    Ok(())
}
