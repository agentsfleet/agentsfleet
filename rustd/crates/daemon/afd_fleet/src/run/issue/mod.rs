//! Writing the run: the durable record that a runner owns a fleet's work.
//!
//! The last write of the run verb, and the one that makes everything before
//! it observable. Until this row exists an assignment is a thread reservation nobody
//! can report against — which is also why the reassignment path is unreachable
//! without it: reassignment looks for a still-`active` run row, and only this
//! writes one.
//!
//! # The metering cursor starts with the row
//!
//! Every run writes its own cursor, `last_metered_at`, in the statement that
//! writes the row, so no run can land over a cursor left from a previous
//! run: the renewal reads it for each slice's delta, and a stale one
//! over-charges the first renewal. A reassigned run is a new row with its own
//! cursor, so it bills only the time its own holder ran.

use af_core::id::Uuid7;
use af_observability::metrics::label::fleet::{DeliveryLane, DeliveryStage};
use af_observability::producers;
use af_wire::decision::DecisionAssignment;
use jiff::Timestamp;
use sqlx::Connection as _;

use crate::error::{Result, query};
use crate::run::envelope::Acquired;
use crate::run::runner_runs;
use crate::run::sql;
use crate::run::store::Runs;

mod refused;
pub use self::refused::{Census, Refused};

/// Statement name, for the context a query failure carries.
const CONTEXT_ISSUE: &str = "run issue";

/// Statement 1 of run issuance: acquires `identity.workspaces` (`FOR KEY SHARE`),
/// active `fleet.fleets` (`FOR KEY SHARE`), and `runner.runners` (`FOR UPDATE`) in
/// canonical lock order in one round-trip.
const LOCK_ISSUE_SCOPE_AND_HOST: &str = include_str!("sql/lock_issue_scope_and_host.sql");

/// What the gates resolved, and what the row records about the money.
///
/// Carried in rather than resolved here: the gates resolve what the run bills
/// and then it issues, so the key it billed is the key it delivers — one
/// resolution, no rotation between the two. A reassignment passes the same gates
/// again, so it carries its own resolution rather than the dead holder's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Billed<'a> {
    /// The tenant whose wallet answers for this run.
    pub tenant_id: &'a Uuid7,
    /// The billing posture, as its wire spelling.
    pub posture: &'a str,
    /// The provider resolved at billing.
    ///
    /// Stored beside the model so the renew gate and the report settle can key
    /// the rate row by `(provider, model)` without re-resolving.
    pub provider: &'a str,
    /// The model resolved at billing.
    pub model: &'a str,
}

/// The issued run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issued {
    /// The run's durable identifier, which the runner reports against.
    pub run_id: Uuid7,
    /// Database timestamp written with the durable run.
    pub created_at: Timestamp,
    /// The exact non-secret selection committed with this run.
    pub decision: Option<Box<DecisionAssignment>>,
    /// Frozen native task and recovery state.
    pub task: Option<af_wire::durable_task::DurableTaskContext<'static>>,
    /// Actual thread deadline after the task's slice was applied.
    pub expires_at: Timestamp,
}

impl Runs {
    /// Issue the run for `acquired` and initialize its metering cursor.
    ///
    /// [`Refused`] when a guard wrote no run, such as an assignment that is no
    /// longer this pass's: its fence was superseded or it lapsed, so another
    /// runner may already hold the same entry. Nothing is written.
    ///
    /// A plain turn reads no task source; a task's turn attaches its task
    /// under the same transaction.
    ///
    /// # Errors
    /// Reports a datastore that would not answer, and an entropy source that
    /// could not produce an identifier. A full host, moved fence or moved
    /// choice rolls back without issuing a run.
    pub async fn issue(
        &self,
        runner_id: &Uuid7,
        acquired: &Acquired,
        billed: Billed<'_>,
        now: Timestamp,
    ) -> Result<core::result::Result<Issued, Refused>> {
        let run_id = self.entropy().uuid7(now)?;
        Box::pin(self.issue_with_id(runner_id, acquired, billed, run_id, now)).await
    }

    pub(crate) async fn issue_with_id(
        &self,
        runner_id: &Uuid7,
        acquired: &Acquired,
        billed: Billed<'_>,
        run_id: Uuid7,
        now: Timestamp,
    ) -> Result<core::result::Result<Issued, Refused>> {
        let _ = now;
        let mut connection = self.pool().acquire().await?;
        let mut transaction = connection.begin().await.map_err(query(CONTEXT_ISSUE))?;
        let host = match self
            .lock_issue_scope_and_host(&mut transaction, acquired, runner_id, billed.tenant_id)
            .await?
        {
            Ok(host) => host,
            Err(refused) => {
                let _rolled_back = transaction.rollback().await;
                return Ok(Err(refused));
            }
        };
        let decision = match self
            .validate_and_freeze(&mut transaction, host, runner_id, &billed)
            .await?
        {
            Ok(decision) => decision,
            Err(refused) => {
                let _rolled_back = transaction.rollback().await;
                return Ok(Err(refused));
            }
        };
        let row = run_row(
            (runner_id, acquired, &billed),
            &run_id,
            decision.as_deref(),
            host.run_version(),
            self.active_connection(),
        );
        let Some(created_at) = row.insert(&mut transaction).await? else {
            let refused = self
                .refused_insert(&mut transaction, runner_id, acquired, billed.tenant_id)
                .await?;
            let _rolled_back = transaction.rollback().await;
            return Ok(Err(refused));
        };
        let Some((task, expires_at)) = crate::durable_task::run::attach(
            &mut transaction,
            acquired,
            (runner_id, &run_id),
            self.limits().tasks.run_seconds(),
        )
        .await?
        else {
            let _rolled_back = transaction.rollback().await;
            return Ok(Err(Refused::Task));
        };
        transaction.commit().await.map_err(query(CONTEXT_ISSUE))?;
        let reap_at = expires_at.min(acquired.held_until);
        let wake_timers = afd_cron::TimerStore::arm_system_timer_on(
            &mut connection,
            self.entropy(),
            afd_cron::TimerType::ExpiryReaper,
            reap_at,
        )
        .await;
        drop(connection);
        self.record_issued_run(
            runner_id,
            &run_id,
            acquired,
            decision.as_deref(),
            wake_timers,
        )
        .await;
        Ok(Ok(Issued {
            run_id,
            created_at,
            decision,
            task,
            expires_at,
        }))
    }

    /// Statement 1 of run issuance: locks `identity.workspaces` and active
    /// `fleet.fleets` (`FOR KEY SHARE`), then `runner.runners` (`FOR UPDATE`)
    /// in one statement, preserving `Refused::Scope` -> `Refused::HostUnproven`
    /// precedence without locking `runner.runners` when the fleet is gone.
    async fn lock_issue_scope_and_host(
        &self,
        transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        acquired: &Acquired,
        runner_id: &Uuid7,
        work_tenant: &Uuid7,
    ) -> Result<core::result::Result<afd_runner::capacity::Held, Refused>> {
        let (digest, connection) = self.host_proof(runner_id);
        let row =
            sqlx::query_as::<_, afd_runner::capacity::OptionalHost>(LOCK_ISSUE_SCOPE_AND_HOST)
                .bind(&acquired.workspace_id)
                .bind(&acquired.fleet_id)
                .bind(sql::FLEET_STATUS_ACTIVE)
                .bind(runner_id)
                .bind(digest)
                .bind(connection)
                .bind(work_tenant)
                .bind(self.connected())
                .fetch_optional(&mut **transaction)
                .await
                .map_err(query(CONTEXT_ISSUE))?;
        let Some(row) = row else {
            return Ok(Err(Refused::Scope));
        };
        Ok(row.into_held().ok_or(Refused::HostUnproven))
    }

    async fn validate_and_freeze(
        &self,
        transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        host: afd_runner::capacity::Held,
        runner_id: &Uuid7,
        billed: &Billed<'_>,
    ) -> Result<core::result::Result<Option<Box<DecisionAssignment>>, Refused>> {
        if let Err(refused) = self.permits_issue(host, runner_id, billed) {
            return Ok(Err(refused));
        }
        super::decision::freeze(
            transaction,
            runner_id,
            host.decision_selected(),
            self.unreadable_profiles(),
        )
        .await
    }

    async fn record_issued_run(
        &self,
        runner_id: &Uuid7,
        run_id: &Uuid7,
        acquired: &Acquired,
        decision: Option<&DecisionAssignment>,
        wake_timers: bool,
    ) {
        if wake_timers {
            afd_cron::TimerStore::publish_wake(&self.streams()).await;
        }
        runner_runs::acquired(runner_id);
        record_issued(run_id, runner_id, acquired, decision);
    }

    /// Whether the locked host may take this run before the insert counts
    /// its workers and rechecks the assignment's deadline itself.
    fn permits_issue(
        &self,
        host: afd_runner::capacity::Held,
        runner_id: &Uuid7,
        billed: &Billed<'_>,
    ) -> core::result::Result<(), Refused> {
        if !host.can_assign() {
            return Err(Refused::HostClosed);
        }
        if !self
            .ticket()
            .is_none_or(|ticket| ticket.permits_revision(host.run_version()))
        {
            return Err(Refused::ChoiceStale);
        }
        if let Some(refusal) = placement_refusal(host, billed) {
            afd_runner::capacity::refused_placement(runner_id, refusal);
            return Err(Refused::Placement);
        }
        Ok(())
    }
}

/// The run row the issue writes, from the assignment, the gates' billing, the
/// minted run identity and the host lock's placement revision.
fn run_row<'a>(
    (runner_id, acquired, billed): (&'a Uuid7, &'a Acquired, &Billed<'a>),
    run_id: &'a Uuid7,
    decision_snapshot: Option<&'a DecisionAssignment>,
    run_version: i64,
    active_connection_id: Option<&'a Uuid7>,
) -> sql::run::RunRow<'a> {
    sql::run::RunRow {
        run_id,
        runner_id,
        fleet_id: &acquired.fleet_id,
        workspace_id: &acquired.workspace_id,
        tenant_id: billed.tenant_id,
        turn_id: &acquired.turn_id,
        turn_created_at: acquired.turn_created_at,
        posture: billed.posture,
        provider: billed.provider,
        model: billed.model,
        fencing_token: acquired.fence.as_i64(),
        status: sql::RUN_STATUS_ACTIVE,
        decision_snapshot,
        run_version,
        held_until: acquired.held_until,
        durable_task_id: acquired.durable_task_id.as_ref(),
        active_connection_id,
        lane_id: &acquired.lane_id,
    }
}

fn record_issued(
    run_id: &Uuid7,
    runner_id: &Uuid7,
    acquired: &Acquired,
    decision: Option<&DecisionAssignment>,
) {
    producers::fleet::delivery_stage(
        DeliveryStage::EventToAssign,
        DeliveryLane::of(&acquired.lane_type),
        af_core::clock::elapsed(acquired.turn_created_at, af_core::clock::now()),
    );

    // Hoisted: the `log` bridge duplicates field expressions and llvm-cov
    // scores the dead copy.
    let run = run_id.as_str();
    let fleet = acquired.fleet_id.as_str();
    let runner = runner_id.as_str();
    let turn_id = acquired.turn_id.as_str();
    let fence = acquired.fence.as_i64();
    let kind = acquired.kind.as_str();
    let decision_model_id = decision.map(|assigned| assigned.profile.model_id.as_str());
    let decision_revision_id = decision.map(|assigned| assigned.revision_id.as_str());
    {
        let (event, run_id, fleet_id, runner_id, agentsfleet_turn_id, fencing_token, message) = (
            &EVENT_RUN_ISSUED,
            &run,
            &fleet,
            &runner,
            &turn_id,
            &fence,
            format_args!("a runner now owns this fleet's work"),
        );
        tracing::debug!(
            message,
            event,
            run_id,
            fleet_id,
            runner_id,
            agentsfleet_turn_id,
            fencing_token,
            kind,
            decision_model_id,
            decision_revision_id
        );
    };
}

/// A run was written and handed to a runner.
///
/// LOG-EVENT (`.orly/standards/domains/logging.md`) value. Dashboards match on this spelling,
/// so changing it is an operator-visible change.
const EVENT_RUN_ISSUED: &str = "run_issued";

/// The placement a tenant's runner may not take: another tenant's work, or work
/// whose model key is the platform's. The assignment filters both; this is the check
/// under the host lock that a hole in that filter cannot pass.
fn placement_refusal(
    host: afd_runner::capacity::Held,
    billed: &Billed<'_>,
) -> Option<afd_runner::capacity::PlacementRefusal> {
    use afd_runner::capacity::PlacementRefusal;
    if !host.serves() {
        return Some(PlacementRefusal::ForeignTenant);
    }
    (host.tenant_owned() && billed.posture == afd_billing::rates::Posture::Platform.as_str())
        .then_some(PlacementRefusal::PlatformModel)
}
