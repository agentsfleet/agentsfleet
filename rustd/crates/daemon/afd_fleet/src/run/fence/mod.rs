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
use sqlx::{FromRow as _, PgConnection, postgres::PgRow};

use crate::error::{Result, query, sequence_corrupt};
use crate::run::sql;
use crate::run::standing::{fence_current, fence_holds};
use crate::run::store::Runs;

/// Statement name, for the context a query failure carries.
const CONTEXT_FENCE: &str = "live fence lookup";

/// The run's fleet, its own token, and its thread row's live fencing sequence,
/// addressed by run id and runner.
///
/// `$1` run, `$2` runner, `$3` the active status; the deadline is read on
/// `statement_timestamp()`.
const SELECT_LIVE_FENCE_BY_RUN: &str = include_str!("select_live_fence_by_run.sql");

/// As [`SELECT_LIVE_FENCE_BY_RUN`], taking `FOR SHARE OF l` on `loops.runs`
/// and comparing expiry against `clock_timestamp()` after the lock wait.
const SELECT_LIVE_FENCE_BY_RUN_SHARED: &str = include_str!("select_live_fence_by_run_shared.sql");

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
    /// The run's fleet and fence, if `runner_id` holds `run_id` live.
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
    ) -> Result<Option<(Uuid7, Fence)>> {
        let mut connection = self.pool().acquire().await?;
        let row = sqlx::query(SELECT_LIVE_FENCE_BY_RUN)
            .bind(run_id)
            .bind(runner_id)
            .bind(sql::RUN_STATUS_ACTIVE)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_FENCE))?;
        decode_live_fence(row)
    }

    /// As [`Self::live_fence_for_run`], holding `FOR SHARE` on `loops.runs` inside
    /// an open write transaction and checking expiry after the lock wait.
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
        decode_live_fence(row)
    }
}

fn decode_live_fence(row: Option<PgRow>) -> Result<Option<(Uuid7, Fence)>> {
    let Some(row) = row else {
        return Ok(None);
    };
    let read = LiveFence::from_row(&row).map_err(query(CONTEXT_FENCE))?;
    Ok(Some((
        read.fleet_id,
        Fence::new(read.own, read.live_seq, read.attempt_matches)?,
    )))
}

/// A fence statement's answer: the run's fleet, its own token, and its row's live one.
#[derive(sqlx::FromRow)]
struct LiveFence {
    fleet_id: Uuid7,
    own: i64,
    live_seq: i64,
    attempt_matches: bool,
}

#[cfg(test)]
mod tests;
