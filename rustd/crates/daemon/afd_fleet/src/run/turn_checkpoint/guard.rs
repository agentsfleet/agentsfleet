//! Parent, connection, thread, run and turn locks precede recovery ownership.

use af_core::id::Uuid7;
use af_wire::run::{CheckpointOperationId, TurnScope, TurnWorkspace};
use sqlx::{Connection as _, PgConnection, Postgres, Transaction};

use super::{TurnCheckpointRefusal, TurnRun};
use crate::{
    Result,
    error::{query, run_cancelled, run_lost, run_not_found, stale_fence},
    run::{Runs, sql},
};

pub(super) struct Current {
    pub id: Uuid7,
    pub fleet_id: Uuid7,
    pub workspace_id: Uuid7,
    /// The turn whose checkpoint this run saves and restores: the asking
    /// turn for an answer's run, and the run's own turn otherwise.
    pub turn_id: Uuid7,
    /// The run's own turn id, matching the head `assign_inputs.sql` folds after.
    pub run_turn_id: Uuid7,
    pub fence: i64,
    pub model: String,
    pub provider: String,
    pub run_expires_at: jiff::Timestamp,
    pub thread_expires_at: jiff::Timestamp,
}

#[derive(sqlx::FromRow)]
struct LockedGuardRow {
    id: Uuid7,
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    turn_id: Uuid7,
    run_turn_id: Uuid7,
    fence: i64,
    thread_fence: i64,
    run_active: bool,
    last_runner_id: Option<Uuid7>,
    live_attempt_id: Option<Uuid7>,
    fleet_status: String,
    model: String,
    provider: String,
    host_ok: bool,
    held_turn_id: Option<Uuid7>,
    run_fence: Option<i64>,
    durable_task_id: Option<Uuid7>,
    durable_task_generation: Option<i64>,
    settled: bool,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    run_expires_at: jiff::Timestamp,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    thread_expires_at: jiff::Timestamp,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    checked_at: jiff::Timestamp,
}

/// Proof cannot outlive its transaction. The outer connection owner closes on cancellation.
pub(super) struct TurnRunGuard<'a> {
    pub tx: Transaction<'a, Postgres>,
    pub current: Current,
    /// The deployment's checkpoint lifetimes, read from the run store.
    pub limits: crate::run::TurnCheckpointLimits,
}

impl<'a> TurnRunGuard<'a> {
    pub(super) async fn lock(
        runs: &Runs,
        connection: &'a mut PgConnection,
        presented: TurnRun<'_>,
    ) -> Result<Self> {
        let mut tx = connection
            .begin()
            .await
            .map_err(query("begin turn checkpoint ownership"))?;
        let (host_digest, host_connection) = runs.host_proof(presented.runner_id);
        let row: LockedGuardRow = sqlx::query_as(include_str!("sql/lock_run.sql"))
            .bind(presented.run_id)
            .bind(presented.runner_id)
            .bind(sql::RUN_STATUS_ACTIVE)
            .bind(afd_turns::Producer::QuestionAnswer.as_str())
            .bind(host_digest)
            .bind(host_connection)
            .bind(runs.connected())
            .bind(afd_runner::capacity::renewable_states())
            .fetch_optional(&mut *tx)
            .await
            .map_err(query("hold ordinary turn checkpoint guard"))?
            .ok_or_else(run_not_found)?;
        if !row.host_ok {
            return Err(run_lost());
        }
        let attempt_matches = row
            .live_attempt_id
            .as_ref()
            .is_none_or(|live| live == &row.id);
        if !exact_fence(row.fence, row.thread_fence, presented.fencing_token) || !attempt_matches {
            return Err(stale_fence());
        }
        if !row.run_active || row.last_runner_id.as_ref() != Some(presented.runner_id) {
            return Err(run_lost());
        }
        if row.fleet_status != sql::FLEET_STATUS_ACTIVE {
            return Err(run_cancelled());
        }
        let held_turn_id = row.held_turn_id.ok_or_else(run_not_found)?;
        if held_turn_id != row.run_turn_id
            || row.run_fence != Some(row.fence)
            || row.settled
            || row.durable_task_id.is_some()
            || row.durable_task_generation.is_some()
        {
            return Err(run_lost());
        }
        if !live(row.run_expires_at, row.thread_expires_at, row.checked_at) {
            return Err(run_lost());
        }
        Ok(Self {
            tx,
            current: Current {
                id: row.id,
                fleet_id: row.fleet_id,
                workspace_id: row.workspace_id,
                turn_id: row.turn_id,
                run_turn_id: row.run_turn_id,
                fence: row.fence,
                model: row.model,
                provider: row.provider,
                run_expires_at: row.run_expires_at,
                thread_expires_at: row.thread_expires_at,
            },
            limits: runs.limits().turn_checkpoints,
        })
    }

    /// Verifies that a post-lock database clock instant still falls within
    /// both the run and thread leases.
    pub(super) fn check_live(&self, now: jiff::Timestamp) -> Result<jiff::Timestamp> {
        if !live(
            self.current.run_expires_at,
            self.current.thread_expires_at,
            now,
        ) {
            return Err(run_lost());
        }
        Ok(now)
    }

    /// Every subsequent lock wait without an inline post-lock clock is
    /// followed by this database-clock proof.
    pub(super) async fn fresh(&mut self) -> Result<jiff::Timestamp> {
        let now: jiff_sqlx::Timestamp = sqlx::query_scalar(include_str!("sql/fresh_clock.sql"))
            .fetch_one(&mut *self.tx)
            .await
            .map_err(query("read post-lock turn clock"))?;
        self.check_live(now.to_jiff())
    }

    pub(super) async fn commit(mut self) -> Result<()> {
        self.fresh().await?;
        self.commit_checked().await
    }

    /// Commits a transaction whose post-lock freshness was already verified.
    pub(super) async fn commit_checked(self) -> Result<()> {
        self.tx
            .commit()
            .await
            .map_err(query("commit ordinary checkpoint ownership"))
    }

    pub(super) fn scope(&self, workspace: TurnWorkspace) -> TurnScope {
        TurnScope {
            workspace_id: CheckpointOperationId(self.current.workspace_id.as_str().to_owned()),
            fleet_id: CheckpointOperationId(self.current.fleet_id.as_str().to_owned()),
            turn_id: CheckpointOperationId(self.current.turn_id.as_str().to_owned()),
            workspace,
        }
    }
}

pub(super) fn id(value: &CheckpointOperationId) -> Result<Uuid7> {
    Uuid7::parse(&value.0).map_err(|_invalid| TurnCheckpointRefusal::Incompatible.into())
}

pub(super) fn exact_fence(run: i64, thread: i64, presented: u64) -> bool {
    run > 0 && run == thread && u64::try_from(run) == Ok(presented)
}

pub(super) fn live(run: jiff::Timestamp, thread: jiff::Timestamp, now: jiff::Timestamp) -> bool {
    run > now && thread > now
}
