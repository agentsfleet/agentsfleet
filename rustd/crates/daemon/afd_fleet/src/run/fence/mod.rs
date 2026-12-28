//! Proving a runner holds a live run on its thread row, and what token it holds.
//!
//! Every memory verb names its run; the statement derives the fleet from the
//! run and reads the live fencing sequence from the run's own `loops.threads`
//! row (`lane_id`).
//!
//! # The token is `u64`, and the column is not
//!
//! `fencing_token` is server-issued and monotonic, so no value this daemon writes
//! is negative. One edited out of band could be, and [`u64::try_from`] refuses
//! it: its `Err` becomes the `sequence_corrupt` refusal rather than a token
//! that wrapped to a huge positive value.

use af_core::id::Uuid7;
use afd_api_wire::fleet::MemoryAccess;
use afd_memory::Access;
use sqlx::{FromRow as _, PgConnection, postgres::PgRow};

use crate::error::{Result, query, sequence_corrupt};
use crate::run::sql;
use crate::run::standing::{fence_current, fence_holds};
use crate::run::store::Runs;

/// Statement name, for the context a query failure carries.
const CONTEXT_FENCE: &str = "live fence lookup";

/// Statement name, for locking the fleet grant row by run.
const CONTEXT_LOCK_FLEET: &str = "lock fleet for memory capture";

/// The run's fleet scope, its own token, and its thread row's live fencing
/// sequence, addressed by run id and runner.
///
/// `$1` run, `$2` runner, `$3` the active status; the deadline is read on
/// `statement_timestamp()`.
const SELECT_LIVE_FENCE_BY_RUN: &str = include_str!("select_live_fence_by_run.sql");

/// As [`SELECT_LIVE_FENCE_BY_RUN`], locking `loops.threads` (`FOR SHARE`)
/// before `loops.runs` (`FOR SHARE`) in separate `MATERIALIZED` CTEs and
/// comparing expiry against `clock_timestamp()` after both locks are held.
const SELECT_LIVE_FENCE_BY_RUN_SHARED: &str = include_str!("select_live_fence_by_run_shared.sql");

/// Resolves the run's fleet and locks only `fleet.fleets` (`FOR NO KEY UPDATE`)
/// without locking `loops.runs`.
///
/// `$1` run, `$2` runner.
const LOCK_FLEET_FOR_RUN: &str = include_str!("lock_fleet_for_run.sql");

/// A proven live run's fleet scope, workspace memory grants, and fencing state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FencedScope {
    pub(crate) fleet_id: Uuid7,
    pub(crate) workspace_id: Uuid7,
    pub(crate) grants: MemoryAccess,
    pub(crate) fence: Fence,
}

/// A live run's own token beside its thread row's live sequence.
///
/// Both, because neither alone decides. A run row stays `active` after a
/// reassignment has moved its row past it, until the reassignment's issue expires it,
/// so "the run is live" says nothing about whether it still holds the row;
/// and a token compared only against the sequence admits any value above it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fence {
    /// The token the run was issued with.
    own: i64,
    /// The row's live sequence.
    live_seq: i64,
    /// Whether the lane's active attempt matches this run (or is unset).
    attempt_matches: bool,
}

impl Fence {
    /// The columns a fence read answers, refused when either sequence is negative:
    /// a negative live sequence has no safe reading (see [`sequence_corrupt`]),
    /// and a negative token is no run's.
    fn new(own: i64, live_seq: i64, attempt_matches: bool) -> Result<Self> {
        if own < 0 || live_seq < 0 {
            return Err(sequence_corrupt());
        }
        Ok(Self {
            own,
            live_seq,
            attempt_matches,
        })
    }

    /// Whether no reassignment has moved the row past this run: the first half
    /// of the rule [`Self::holds`] applies, from the same function.
    pub(crate) const fn current(self) -> bool {
        self.attempt_matches && fence_current(self.own, self.live_seq)
    }

    /// Whether this run still holds its row and `presented` is its own
    /// token: the rule report and renew apply, through the same function.
    pub(crate) fn holds(self, presented: u64) -> bool {
        self.attempt_matches && fence_holds(self.own, self.live_seq, presented)
    }

    /// The run's own token, for the line a refusal logs.
    pub(crate) const fn own(self) -> i64 {
        self.own
    }

    /// The row's live sequence, for the line a refusal logs.
    pub(crate) const fn live_seq(self) -> i64 {
        self.live_seq
    }
}

impl Runs {
    /// The run's fleet scope and fence, if `runner_id` holds `run_id` live.
    ///
    /// `None` means no live run — expired, reassigned, or another runner's.
    /// The fleet comes from the run row itself, so no caller can reach one
    /// fleet's memory holding another's run.
    ///
    /// # Errors
    /// Reports a datastore that would not answer, and a stored sequence that is
    /// not a sequence.
    pub(crate) async fn live_fence_for_run(
        &self,
        runner_id: &Uuid7,
        run_id: &Uuid7,
    ) -> Result<Option<FencedScope>> {
        let mut connection = self.pool().acquire().await?;
        self.live_fence_for_run_on(&mut connection, runner_id, run_id)
            .await
    }

    /// As [`Self::live_fence_for_run`], reusing a caller-held connection.
    pub(crate) async fn live_fence_for_run_on(
        &self,
        connection: &mut PgConnection,
        runner_id: &Uuid7,
        run_id: &Uuid7,
    ) -> Result<Option<FencedScope>> {
        let row = sqlx::query(SELECT_LIVE_FENCE_BY_RUN)
            .bind(run_id)
            .bind(runner_id)
            .bind(sql::RUN_STATUS_ACTIVE)
            .fetch_optional(connection)
            .await
            .map_err(query(CONTEXT_FENCE))?;
        decode_live_fence_scope(row)
    }

    /// As [`Self::live_fence_for_run`], locking `loops.threads` (`FOR SHARE`)
    /// before `loops.runs` (`FOR SHARE`) inside an open write transaction and
    /// checking expiry after both lock waits.
    pub(crate) async fn live_fence_for_run_shared(
        &self,
        connection: &mut PgConnection,
        runner_id: &Uuid7,
        run_id: &Uuid7,
    ) -> Result<Option<(Uuid7, Fence)>> {
        let row = sqlx::query(SELECT_LIVE_FENCE_BY_RUN_SHARED)
            .bind(run_id)
            .bind(runner_id)
            .bind(sql::RUN_STATUS_ACTIVE)
            .fetch_optional(connection)
            .await
            .map_err(query(CONTEXT_FENCE))?;
        decode_shared_live_fence(row)
    }

    /// Resolves `run_id`'s fleet and locks only `fleet.fleets` (`FOR NO KEY UPDATE`)
    /// on the caller's capture transaction, returning `(fleet_id, Access)`.
    pub(crate) async fn lock_fleet_for_run(
        &self,
        connection: &mut PgConnection,
        runner_id: &Uuid7,
        run_id: &Uuid7,
    ) -> Result<Option<(Uuid7, Access)>> {
        let Some(row) = sqlx::query_as::<_, LockedFleetForRun>(LOCK_FLEET_FOR_RUN)
            .bind(run_id)
            .bind(runner_id)
            .fetch_optional(connection)
            .await
            .map_err(query(CONTEXT_LOCK_FLEET))?
        else {
            return Ok(None);
        };
        let grants = MemoryAccess {
            read: row.memory_reads_workspace,
            publish: row.memory_publishes_workspace,
        };
        Ok(Some((row.id, Access::new(row.workspace_id, grants))))
    }
}

fn decode_live_fence_scope(row: Option<PgRow>) -> Result<Option<FencedScope>> {
    let Some(row) = row else {
        return Ok(None);
    };
    let read = LiveFence::from_row(&row).map_err(query(CONTEXT_FENCE))?;
    Ok(Some(FencedScope {
        fleet_id: read.fleet_id,
        workspace_id: read.workspace_id,
        grants: MemoryAccess {
            read: read.memory_reads_workspace,
            publish: read.memory_publishes_workspace,
        },
        fence: Fence::new(read.own, read.live_seq, read.attempt_matches)?,
    }))
}

fn decode_shared_live_fence(row: Option<PgRow>) -> Result<Option<(Uuid7, Fence)>> {
    let Some(row) = row else {
        return Ok(None);
    };
    let read = SharedLiveFence::from_row(&row).map_err(query(CONTEXT_FENCE))?;
    Ok(Some((
        read.fleet_id,
        Fence::new(read.own, read.live_seq, read.attempt_matches)?,
    )))
}

/// A fence statement's answer: the run's fleet scope, its own token, and its row's live one.
#[derive(sqlx::FromRow)]
struct LiveFence {
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    memory_reads_workspace: bool,
    memory_publishes_workspace: bool,
    own: i64,
    live_seq: i64,
    attempt_matches: bool,
}

/// A locked fence statement's answer inside a capture transaction.
#[derive(sqlx::FromRow)]
struct SharedLiveFence {
    fleet_id: Uuid7,
    own: i64,
    live_seq: i64,
    attempt_matches: bool,
}

/// A locked `fleet.fleets` grant row resolved from `loops.runs`.
#[derive(sqlx::FromRow)]
struct LockedFleetForRun {
    id: Uuid7,
    workspace_id: Uuid7,
    memory_reads_workspace: bool,
    memory_publishes_workspace: bool,
}

#[cfg(test)]
mod tests;
