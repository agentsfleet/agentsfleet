//! Assign a thread and its exact oldest unsettled turn in one transaction.

use std::collections::HashSet;

use af_core::id::Uuid7;

use af_observability::producers;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use sqlx::Connection as _;

use super::claim::{ClaimOutcome, commit_head_turn};
use super::row::HeadTurn;
use super::{PollCost, started};
use crate::error::{Result, query};
use crate::run::affinity;
use crate::run::assignment::{RecoveryKey, RecoveryScan};
use crate::run::envelope::Acquired;
use crate::run::runner_runs;
use crate::run::sql::{self, queue};
use crate::run::store::Runs;

/// Query context shared by the assignment's transaction operations.
pub(super) const CONTEXT: &str = "turn ledger assignment";

#[derive(sqlx::FromRow)]
struct ExpiryRow {
    earliest: Option<jiff_sqlx::Timestamp>,
    checked_at: jiff_sqlx::Timestamp,
}

#[derive(sqlx::FromRow)]
struct Candidate {
    fleet_id: Uuid7,
    durable_task_id: Option<Uuid7>,
    turn_id: Uuid7,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    turn_created_at: Timestamp,
}

impl Runs {
    /// A bounded candidate scan followed by atomic thread-and-head assignments.
    pub(super) async fn ledger_counted(
        &self,
        runner: &Uuid7,
        parked: &[Uuid7],
        recovery: Option<&mut RecoveryScan>,
        cost: &mut PollCost,
    ) -> Result<Option<Acquired>> {
        let hint = if recovery.is_some() {
            None
        } else {
            self.wake().take()
        };
        let parked: Vec<&Uuid7> = parked.iter().collect();
        let mut connection = self.pool().acquire().await?;
        if recovery.is_none() {
            match self
                .claim_ready_lane(&mut connection, runner, &parked, hint.as_ref())
                .await?
            {
                ClaimOutcome::Claimed(acquired) => {
                    cost.candidates_scanned = 1;
                    producers::fleet::run_started(started(acquired.kind));
                    affinity::count_resumed(&acquired);
                    return Ok(Some(*acquired));
                }
                ClaimOutcome::EmptyQueue => return Ok(None),
                ClaimOutcome::Fallback => {}
            }
        }
        let after = recovery.as_ref().and_then(|scan| scan.after.as_ref());
        let candidates: Vec<Candidate> = sqlx::query_as(queue::SELECT_CANDIDATES)
            .bind(sql::FLEET_STATUS_ACTIVE)
            .bind(runner)
            .bind(i64::try_from(self.limits().assign_batch_size).unwrap_or(i64::MAX))
            .bind(self.clock().offline_after())
            .bind(sql::RUNNER_STATUS_ACTIVE)
            .bind(&parked)
            .bind(hint.as_ref())
            .bind(af_wire::durable_task::CAPABILITY)
            .bind(af_wire::durable_task::DurableTaskState::Ready.as_str())
            .bind(af_wire::durable_task::DurableTaskState::Running.as_str())
            .bind(recovery.is_some())
            .bind(after.map(|key| key.created.to_sqlx()))
            .bind(after.map(|key| &key.turn))
            .bind(self.checkpoint_resume_enabled())
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT))?;
        cost.candidates_scanned = u64::try_from(candidates.len()).unwrap_or(u64::MAX);
        for candidate in &candidates {
            if let Some(acquired) = self
                .ledger_assign(
                    &mut connection,
                    &candidate.fleet_id,
                    candidate.durable_task_id.as_ref(),
                    runner,
                )
                .await?
            {
                if let Some(scan) = recovery {
                    record_assignment(scan, self.limits().assign_batch_size);
                }
                producers::fleet::run_started(started(acquired.kind));
                affinity::count_resumed(&acquired);
                return Ok(Some(acquired));
            }
        }
        if let Some(scan) = recovery {
            record_page_end(scan, candidates, self.limits().assign_batch_size);
        }
        Ok(None)
    }

    /// Roll back the thread too when the head is locked or gone.
    async fn ledger_assign(
        &self,
        connection: &mut sqlx::PgConnection,
        fleet: &Uuid7,
        durable_task_id: Option<&Uuid7>,
        runner: &Uuid7,
    ) -> Result<Option<Acquired>> {
        let runtime_line_id = self.entropy().uuid7(af_core::clock::now())?;
        let mut transaction = connection.begin().await.map_err(query(CONTEXT))?;
        let row: Option<HeadTurn> = sqlx::query_as(queue::ASSIGN_HEAD)
            .bind(fleet)
            .bind(runner)
            .bind(self.clock().ttl())
            .bind(self.clock().offline_after())
            .bind(sql::RUNNER_STATUS_ACTIVE)
            .bind(sql::RUN_STATUS_ACTIVE)
            .bind(sql::RUN_STATUS_EXPIRED)
            .bind(af_wire::durable_task::CAPABILITY)
            .bind(af_wire::durable_task::DurableTaskState::Ready.as_str())
            .bind(af_wire::durable_task::DurableTaskState::Running.as_str())
            .bind(sql::FLEET_STATUS_ACTIVE)
            .bind(af_core::turn::status::RECEIVED)
            .bind(self.checkpoint_resume_enabled())
            .bind(afd_turns::Producer::QuestionAnswer.as_str())
            .bind(durable_task_id)
            .bind(afd_billing::nanos::MS_PER_SEC)
            .bind(afd_billing::RUN_NANOS_PER_SEC)
            .bind(af_wire::usage::LineKind::Runtime.as_str())
            .bind(i64::from(u32::MAX))
            .bind(&runtime_line_id)
            .bind(self.active_connection())
            .bind(af_core::lane::lane_type::CHAT)
            .bind(af_core::lane::lane_type::TASK)
            .bind(self.claim_status())
            .bind(afd_turns::Producer::SlackMention.as_str())
            .bind(afd_app::Provider::Slack.id())
            .bind(afd_app::slack::PERSON_ACTOR_PATTERN)
            .bind(afd_app::slack::PERSON_ACTOR_SEPARATOR)
            .bind(self.stream_revision())
            .bind(af_core::lane::status::ASSIGNING)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(query(CONTEXT))?;
        let Some(row) = row else {
            transaction.rollback().await.map_err(query(CONTEXT))?;
            return Ok(None);
        };
        let acquired = commit_head_turn(transaction, row, runner).await?;
        Ok(Some(acquired))
    }

    /// Reaps a bounded batch of overdue active attempts, meters their tail runtime up to
    /// `LEAST(clock_timestamp(), run_expires_at)`, and stamps `billed_at` so revoked
    /// runners delete cleanly. Returns the unique fleets that had attempts reaped.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn reap_expired_runs(&self) -> Result<Vec<Uuid7>> {
        self.reap(None).await
    }

    /// Reaps `run` alone when it is overdue, leaving every other attempt as it
    /// is, and returns the fleets it freed. A refused report ends only its own
    /// run, so it must not take another fleet's overdue attempt with it.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn reap_expired_run(&self, run: &Uuid7) -> Result<Vec<Uuid7>> {
        self.reap(Some(run)).await
    }

    async fn reap(&self, only: Option<&Uuid7>) -> Result<Vec<Uuid7>> {
        const REAP_BATCH_LIMIT: i64 = 64;
        const CONTEXT_REAP: &str = "reap expired runs";
        let mut connection = self.pool().acquire().await?;
        let rows: Vec<(Uuid7, Option<Uuid7>)> = sqlx::query_as(queue::REAP_EXPIRED_RUNS)
            .bind(sql::RUN_STATUS_ACTIVE)
            .bind(sql::RUN_STATUS_EXPIRED)
            .bind(afd_billing::nanos::MS_PER_SEC)
            .bind(afd_billing::RUN_NANOS_PER_SEC)
            .bind(af_wire::usage::LineKind::Runtime.as_str())
            .bind(i64::from(u32::MAX))
            .bind(REAP_BATCH_LIMIT)
            .bind(af_core::lane::status::IDLE)
            .bind(only)
            .bind(af_core::lane::status::ASSIGNING)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_REAP))?;
        drop(connection);
        let mut seen = HashSet::with_capacity(rows.len());
        let mut fleets = Vec::with_capacity(rows.len());
        for (fleet_id, runner_id) in rows {
            if let Some(runner_id) = runner_id {
                runner_runs::expired(&runner_id);
            }
            if seen.insert(fleet_id.clone()) {
                fleets.push(fleet_id);
            }
        }
        Ok(fleets)
    }

    /// Returns the earliest expiry among active unsettled attempts eligible for
    /// [`Self::reap_expired_runs`] alongside the database clock at read time.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn next_reap_expiry(&self) -> Result<afd_runner::ExpirySnapshot> {
        const CONTEXT_NEXT_REAP: &str = "read next active attempt reap expiry";
        let mut connection = self.pool().acquire().await?;
        let row: ExpiryRow = sqlx::query_as(queue::NEXT_REAP_EXPIRY)
            .bind(sql::RUN_STATUS_ACTIVE)
            .fetch_one(&mut *connection)
            .await
            .map_err(query(CONTEXT_NEXT_REAP))?;
        Ok(afd_runner::ExpirySnapshot {
            earliest: row.earliest.map(jiff_sqlx::Timestamp::to_jiff),
            checked_at: row.checked_at.to_jiff(),
        })
    }
}

fn record_assignment(scan: &mut RecoveryScan, batch: usize) {
    if scan.after.is_some() {
        scan.assignments_after_skip += 1;
        if scan.assignments_after_skip >= batch {
            *scan = RecoveryScan::default();
        }
    }
}

fn record_page_end(scan: &mut RecoveryScan, mut candidates: Vec<Candidate>, batch: usize) {
    if candidates.len() == batch
        && let Some(last) = candidates.pop()
    {
        scan.after = Some(RecoveryKey {
            created: last.turn_created_at,
            turn: last.turn_id,
        });
        scan.deferred = true;
    } else {
        *scan = RecoveryScan::default();
    }
}
