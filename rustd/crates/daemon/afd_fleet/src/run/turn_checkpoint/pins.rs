//! A pin grants bounded custody only after live connection and run proof.

use af_core::id::Uuid7;
use af_wire::durable_task::CheckpointPin;
use af_wire::run::{TurnCheckpointRef, TurnCheckpointResponse};

use super::{
    TurnCheckpointRefusal, TurnRun, allocation,
    guard::{self, TurnRunGuard},
    row::Plan,
    transaction,
};
use crate::{Result, error::query, run::Runs};

#[derive(sqlx::FromRow)]
pub(super) struct Pin {
    id: Uuid7,
    owner_run_id: Uuid7,
    owner_fence: i64,
    kind: String,
    operation_id: Uuid7,
    #[sqlx(try_from = "i64")]
    resource_version: u64,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub(super) expires_at: jiff::Timestamp,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    operation_expires_at: jiff::Timestamp,
    released: bool,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    pub(super) checked_at: jiff::Timestamp,
}

#[derive(sqlx::FromRow)]
struct OptionalReaderPin {
    id: Option<Uuid7>,
    owner_run_id: Option<Uuid7>,
    owner_fence: Option<i64>,
    kind: Option<String>,
    operation_id: Option<Uuid7>,
    resource_version: Option<i64>,
    expires_at: Option<jiff_sqlx::Timestamp>,
    operation_expires_at: Option<jiff_sqlx::Timestamp>,
    released: Option<bool>,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    checked_at: jiff::Timestamp,
}

impl OptionalReaderPin {
    fn into_parts(self) -> (Option<Pin>, jiff::Timestamp) {
        let checked_at = self.checked_at;
        let pin = match (
            self.id,
            self.owner_run_id,
            self.owner_fence,
            self.kind,
            self.operation_id,
            self.resource_version,
            self.expires_at,
            self.operation_expires_at,
            self.released,
        ) {
            (
                Some(id),
                Some(owner_run_id),
                Some(owner_fence),
                Some(kind),
                Some(operation_id),
                Some(resource_version),
                Some(expires_at),
                Some(operation_expires_at),
                Some(released),
            ) => Some(Pin {
                id,
                owner_run_id,
                owner_fence,
                kind,
                operation_id,
                // `runner.checkpoint_pins` enforces `CHECK (resource_version > 0)`.
                resource_version: resource_version.unsigned_abs(),
                expires_at: expires_at.to_jiff(),
                operation_expires_at: operation_expires_at.to_jiff(),
                released,
                checked_at,
            }),
            _ => None,
        };
        (pin, checked_at)
    }
}

impl Pin {
    pub(super) fn wire(&self) -> CheckpointPin {
        CheckpointPin {
            id: self.id.as_str().to_owned(),
            resource_version: self.resource_version,
            operation_deadline: self.operation_expires_at,
            expires_at: self.expires_at,
        }
    }

    fn proves(&self, owner: &TurnRunGuard<'_>, now: jiff::Timestamp) -> bool {
        self.belongs(owner, super::WRITER) && self.live(now)
    }

    pub(super) fn belongs(&self, owner: &TurnRunGuard<'_>, kind: &str) -> bool {
        self.owner_run_id == owner.current.id
            && self.owner_fence == owner.current.fence
            && self.kind == kind
    }

    pub(super) fn live(&self, now: jiff::Timestamp) -> bool {
        !self.released
            && self.expires_at > now
            && self.operation_expires_at > now
            && self.expires_at <= self.operation_expires_at
    }
}

pub(super) async fn writer(owner: &mut TurnRunGuard<'_>, checkpoint: &Uuid7) -> Result<Pin> {
    let pin: Pin = sqlx::query_as(include_str!("sql/writer_pin.sql"))
        .bind(checkpoint)
        .bind(super::WRITER)
        .fetch_optional(&mut *owner.tx)
        .await
        .map_err(query("lock original turn writer pin"))?
        .ok_or(TurnCheckpointRefusal::Conflict)?;
    let now = owner.check_live(pin.checked_at)?;
    if !pin.proves(owner, now) {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    Ok(pin)
}

pub(super) async fn insert(
    runs: &Runs,
    owner: &mut TurnRunGuard<'_>,
    checkpoint: &Uuid7,
    deadline: jiff::Timestamp,
    operation: &Uuid7,
    now: jiff::Timestamp,
) -> Result<Pin> {
    let id = runs.entropy().uuid7(now)?;
    insert_on(owner, &id, checkpoint, deadline, super::WRITER, operation).await
}

async fn insert_on(
    owner: &mut TurnRunGuard<'_>,
    id: &Uuid7,
    checkpoint: &Uuid7,
    deadline: jiff::Timestamp,
    kind: &str,
    operation: &Uuid7,
) -> Result<Pin> {
    let pin: Pin = sqlx::query_as(include_str!("sql/pin_insert.sql"))
        .bind(id)
        .bind(checkpoint)
        .bind(kind)
        .bind(&owner.current.id)
        .bind(owner.current.fence)
        .bind(jiff_sqlx::Timestamp::from(deadline))
        .bind(owner.limits.pin_seconds())
        .bind(operation)
        .fetch_one(&mut *owner.tx)
        .await
        .map_err(query("allocate bounded turn writer pin"))?;
    owner.check_live(pin.checked_at)?;
    Ok(pin)
}

pub(super) async fn exact(
    owner: &mut TurnRunGuard<'_>,
    reference: &TurnCheckpointRef,
) -> Result<Pin> {
    sqlx::query_as(include_str!("sql/pin.sql"))
        .bind(guard::id(&reference.pin_id)?)
        .bind(guard::id(&reference.checkpoint_id)?)
        .fetch_optional(&mut *owner.tx)
        .await
        .map_err(query("lock exact turn checkpoint custody"))?
        .ok_or_else(|| TurnCheckpointRefusal::Conflict.into())
}

/// Releases `pin`, which every caller has locked and proved this run's own,
/// so the statement always matches it.
pub(super) async fn release(owner: &mut TurnRunGuard<'_>, pin: &Pin) -> Result<jiff::Timestamp> {
    let checked_at: jiff_sqlx::Timestamp = sqlx::query_scalar(include_str!("sql/pin_release.sql"))
        .bind(&pin.id)
        .bind(&owner.current.id)
        .bind(owner.current.fence)
        .fetch_one(&mut *owner.tx)
        .await
        .map_err(query("release exact owned turn checkpoint pin"))?;
    owner.check_live(checked_at.to_jiff())
}

pub(super) async fn reader(
    runs: &Runs,
    owner: &mut TurnRunGuard<'_>,
    checkpoint: &Uuid7,
    operation: &Uuid7,
) -> Result<Pin> {
    let row: OptionalReaderPin = sqlx::query_as(include_str!("sql/reader_pin.sql"))
        .bind(checkpoint)
        .bind(&owner.current.id)
        .bind(owner.current.fence)
        .bind(super::READER)
        .bind(operation)
        .fetch_one(&mut *owner.tx)
        .await
        .map_err(query("read original turn restore custody"))?;
    let (previous, checked_at) = row.into_parts();
    let now = owner.check_live(checked_at)?;
    if let Some(pin) = previous {
        if pin.operation_id != *operation || !pin.belongs(owner, super::READER) || !pin.live(now) {
            return Err(TurnCheckpointRefusal::Conflict.into());
        }
        return Ok(pin);
    }
    let id = runs.entropy().uuid7(now)?;
    let duration = owner.limits.transfer_window;
    let deadline = af_core::clock::after(now, duration);
    insert_on(owner, &id, checkpoint, deadline, super::READER, operation).await
}

/// What a custody update does to the pin it names.
#[derive(Debug, Clone, Copy)]
pub(super) enum Change {
    /// Extend the pin from the resource version the caller last saw.
    Renew(u64),
    Release,
    /// Give up a pending capture without moving the head.
    Abandon,
}

pub(super) async fn update(
    runs: &Runs,
    run: TurnRun<'_>,
    reference: &TurnCheckpointRef,
    change: Change,
) -> Result<TurnCheckpointResponse> {
    let mut connection = transaction::acquire(runs.pool()).await?;
    let mut owner = TurnRunGuard::lock(runs, &mut connection, run).await?;
    allocation::head(&mut owner).await?;
    let plan = Plan::load(&mut owner, &guard::id(&reference.checkpoint_id)?).await?;
    let pin = exact(&mut owner, reference).await?;
    if !pin.belongs(&owner, super::WRITER) && !pin.belongs(&owner, super::READER) {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    let response = update_owned(&mut owner, &plan, pin, change).await?;
    owner.commit_checked().await?;
    transaction::recycle(connection);
    Ok(response)
}

async fn renew(
    owner: &mut TurnRunGuard<'_>,
    pin: Pin,
    expected: u64,
    now: jiff::Timestamp,
) -> Result<Pin> {
    if pin.resource_version != expected {
        return if expected.checked_add(1) == Some(pin.resource_version) {
            Ok(pin)
        } else {
            Err(TurnCheckpointRefusal::Conflict.into())
        };
    }
    let expected = i64::try_from(expected).map_err(|_overflow| TurnCheckpointRefusal::Limit)?;
    // A writer renews within its operation's deadline. A reader's moves
    // with the renewal: a restore reads its generation for as long as it
    // renews, which only the run's fence ends.
    let reader = pin.belongs(owner, super::READER);
    let renewed: Pin = sqlx::query_as(include_str!("sql/pin_renew.sql"))
        .bind(&pin.id)
        .bind(expected)
        .bind(i64::MAX)
        .bind(jiff_sqlx::Timestamp::from(now))
        .bind(owner.limits.pin_seconds())
        .bind(reader)
        .fetch_optional(&mut *owner.tx)
        .await
        .map_err(query(
            "renew turn pin, a reader's past its operation deadline",
        ))?
        .ok_or(TurnCheckpointRefusal::Limit)?;
    owner.check_live(renewed.checked_at)?;
    Ok(renewed)
}

async fn abandon(owner: &mut TurnRunGuard<'_>, plan: &Plan, pin: &Pin) -> Result<()> {
    if plan.ready
        || !pin.belongs(owner, super::WRITER)
        || plan.owner_run_id != owner.current.id
        || plan.owner_fence != owner.current.fence
    {
        return Err(TurnCheckpointRefusal::Conflict.into());
    }
    sqlx::query(include_str!("sql/abandon.sql"))
        .bind(&plan.id)
        .execute(&mut *owner.tx)
        .await
        .map_err(query(
            "abandon pending turn capture without moving the head",
        ))?;
    release(owner, pin).await?;
    Ok(())
}

async fn update_owned(
    owner: &mut TurnRunGuard<'_>,
    plan: &Plan,
    pin: Pin,
    change: Change,
) -> Result<TurnCheckpointResponse> {
    match change {
        Change::Renew(resource_version) => {
            let now = owner.check_live(pin.checked_at)?;
            if plan.abandoned || !pin.live(now) {
                return Err(TurnCheckpointRefusal::Conflict.into());
            }
            Ok(TurnCheckpointResponse::PinRenewed(
                renew(owner, pin, resource_version, now).await?.wire(),
            ))
        }
        Change::Release => {
            release(owner, &pin).await?;
            Ok(TurnCheckpointResponse::PinReleased)
        }
        Change::Abandon => {
            abandon(owner, plan, &pin).await?;
            Ok(TurnCheckpointResponse::Abandoned)
        }
    }
}
