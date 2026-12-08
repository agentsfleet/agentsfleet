//! Assign a thread and its exact oldest unsettled turn in one transaction.

use af_core::id::Uuid7;

use af_observability::metrics::label::fleet::ParkedAssignment;
use af_observability::producers;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use sqlx::Connection as _;

use super::{PollCost, started};
use crate::error::{Result, query};
use crate::run::affinity::{self, Fence};
use crate::run::assignment::{RecoveryKey, RecoveryScan};
use crate::run::envelope::{Acquired, HeadKind, Kind, Opened};
use crate::run::installed::FleetWithSession;
use crate::run::runner_runs;
use crate::run::sql::{self, queue};
use crate::run::store::Runs;
use crate::run::turn::{Delivery, Received};
use afd_credential::provider::cache::PlatformKeyKey;

/// Query context shared by the assignment's transaction operations.
const CONTEXT: &str = "turn ledger assignment";

/// The turn row whose thread and fence the transaction just won.
#[derive(Debug, sqlx::FromRow)]
struct HeadTurn {
    predecessor_run_id: Option<Uuid7>,
    /// The lapsed holder whose run this assignment expired, if it was still active.
    expired_runner_id: Option<Uuid7>,
    turn_id: Uuid7,
    workspace_id: Uuid7,
    durable_task_id: Option<Uuid7>,
    actor: String,
    event_type: String,
    request_json: String,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    turn_created_at: Timestamp,
    redelivered: bool,
    fencing_token: i64,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    run_expires_at: Timestamp,
    parked: bool,
    keeper: Option<Uuid7>,
    reassigned: bool,
    earlier_runs: i64,
    tenant_id: Uuid7,
    #[sqlx(flatten)]
    memory: MemoryScope,
    #[sqlx(flatten)]
    setup: FleetWithSession,
    #[sqlx(flatten)]
    opened: OpenedRow,
}

/// The fleet's memory flags, as the assignment read them.
#[derive(Debug, sqlx::FromRow)]
struct MemoryScope {
    memory_reads_workspace: bool,
    memory_publishes_workspace: bool,
}

/// The event the assignment opened or met on the turn, and the fleet's counters.
#[derive(Debug, sqlx::FromRow)]
struct OpenedRow {
    inserted: bool,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    opened_at: Timestamp,
    event_status: String,
    event_count: i64,
    budget_used_nanos: i64,
    catalogue_version: i64,
    platform_secret_id: Option<Uuid7>,
    platform_secret_digest: Option<String>,
    inputs_waiting: bool,
    #[sqlx(flatten)]
    head: HeadRow,
}

/// What the assignment read about the head turn and the host that takes it.
#[derive(Debug, sqlx::FromRow)]
struct HeadRow {
    /// Whether the head turn belongs to a durable task.
    tasked: bool,
    /// Whether the turn may resolve a turn checkpoint.
    may_resume_checkpoint: bool,
    /// Whether the host may judge the run's tasks.
    judged: bool,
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
            .fetch_optional(&mut *transaction)
            .await
            .map_err(query(CONTEXT))?;
        let Some(row) = row else {
            transaction.rollback().await.map_err(query(CONTEXT))?;
            return Ok(None);
        };
        let displaced_park = row.parked && row.keeper.as_ref() != Some(runner);
        let expired = row.expired_runner_id.clone();
        let acquired = row.acquired(fleet, runner);
        transaction.commit().await.map_err(query(CONTEXT))?;
        let row_kind = if acquired.durable_task_id.is_some() {
            "task"
        } else {
            "fleet"
        };
        let (event, fleet_id, durable_task_id, fencing_token) = (
            "thread_fence_assigned",
            fleet.as_str(),
            acquired.durable_task_id.as_ref().map(Uuid7::as_str),
            acquired.fence.as_i64(),
        );
        tracing::info!(event, fleet_id, row_kind, durable_task_id, fencing_token);
        if let Some(expired) = &expired {
            runner_runs::expired(expired);
        }
        if displaced_park {
            producers::fleet::park::assigned(ParkedAssignment::OtherAfterLapse);
        }
        Ok(Some(acquired))
    }

    /// Reaps a bounded batch of overdue active runs, meters their tail runtime up to
    /// `LEAST(clock_timestamp(), run_expires_at)`, and stamps `billed_at` so revoked
    /// runners delete cleanly (`M266_001` §4). Returns the unique fleets that had runs reaped.
    ///
    /// # Errors
    /// Propagates entropy or datastore failures.
    pub async fn reap_expired_runs(&self, now: Timestamp) -> Result<Vec<Uuid7>> {
        const REAP_BATCH_LIMIT: usize = 64;
        const CONTEXT_REAP: &str = "reap expired runs";
        let mut line_ids = Vec::with_capacity(REAP_BATCH_LIMIT);
        for _ in 0..REAP_BATCH_LIMIT {
            line_ids.push(self.entropy().uuid7(now)?);
        }
        let mut connection = self.pool().acquire().await?;
        let rows: Vec<(Uuid7, Option<Uuid7>)> = sqlx::query_as(queue::REAP_EXPIRED_RUNS)
            .bind(sql::RUN_STATUS_ACTIVE)
            .bind(sql::RUN_STATUS_EXPIRED)
            .bind(afd_billing::nanos::MS_PER_SEC)
            .bind(afd_billing::RUN_NANOS_PER_SEC)
            .bind(af_wire::usage::LineKind::Runtime.as_str())
            .bind(i64::from(u32::MAX))
            .bind(&line_ids)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_REAP))?;
        drop(connection);
        let mut fleets = Vec::new();
        for (fleet_id, runner_id) in rows {
            if let Some(runner_id) = runner_id {
                runner_runs::expired(&runner_id);
            }
            if !fleets.contains(&fleet_id) {
                fleets.push(fleet_id);
            }
        }
        Ok(fleets)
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

impl HeadTurn {
    /// Build the same downstream envelope from the committed ledger payload.
    fn acquired(self, fleet: &Uuid7, runner: &Uuid7) -> Acquired {
        // The outer join finds a prior run only when the turn has been
        // issued before.
        let kind = if self.reassigned {
            Kind::Reassigned
        } else {
            Kind::Fresh
        };
        // A false `inserted` is a turn an earlier writer already opened: its
        // stored status says whether it is still running.
        let delivery = self.opened.delivery();
        let OpenedRow {
            inserted,
            opened_at,
            event_count,
            budget_used_nanos,
            catalogue_version,
            platform_secret_id,
            platform_secret_digest,
            inputs_waiting,
            head:
                HeadRow {
                    tasked,
                    may_resume_checkpoint,
                    judged,
                },
            ..
        } = self.opened;
        let platform_key = platform_secret_id
            .zip(platform_secret_digest)
            .map(|(secret, digest)| PlatformKeyKey::observed(catalogue_version, secret, digest));
        let opened = Opened {
            received: Received {
                delivery,
                // The snapshot plus this statement's own insert, which the
                // counting trigger's write cannot show to its own statement.
                counters: inserted.then_some(afd_api_wire::tail::FleetCounters {
                    events_processed: event_count,
                    budget_used_nanos,
                }),
                opened_at,
            },
            tenant_id: self.tenant_id,
            catalogue_version,
            platform_key,
            memory: afd_api_wire::fleet::MemoryAccess {
                read: self.memory.memory_reads_workspace,
                publish: self.memory.memory_publishes_workspace,
            },
            inputs_waiting,
            head: if tasked {
                HeadKind::DurableTask
            } else {
                HeadKind::Plain
            },
            may_resume_checkpoint,
            judged,
            setup: self.setup,
        };
        Acquired {
            predecessor_run_id: self.predecessor_run_id,
            fleet_id: fleet.clone(),
            durable_task_id: self.durable_task_id,
            fence: Fence::from_i64(self.fencing_token),
            held_until: self.run_expires_at,
            kind,
            turn_id: self.turn_id,
            actor: self.actor,
            event_type: self.event_type,
            request_json: self.request_json,
            workspace_id: self.workspace_id.clone(),
            turn_created_at: self.turn_created_at,
            resume_park: self.parked && self.keeper.as_ref() == Some(runner) && kind == Kind::Fresh,
            redelivered: self.redelivered,
            earlier_runs: self.earlier_runs,
            opened,
        }
    }
}

impl OpenedRow {
    fn delivery(&self) -> Delivery {
        if self.inserted {
            Delivery::First
        } else if self.event_status == af_core::turn::status::RECEIVED {
            Delivery::Repeat
        } else {
            Delivery::Terminal
        }
    }
}
