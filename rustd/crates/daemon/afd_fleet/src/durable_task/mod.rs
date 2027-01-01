//! Durable objective ownership within the existing turn and run path.
//!
//! The store owns native rows and transitions. Its pool remains the run
//! store's private pool, and task work never introduces a competing queue.

pub(crate) mod accept;
mod bindings;
pub(crate) mod checkpoint;
mod continuation;
mod control;
mod control_ops;
mod decision;
mod dependencies;
mod effects;
mod execution;
mod fetch;
mod github;
mod guard;
mod head;
mod head_retry;
mod implementation;
mod input_receipt;
pub(crate) mod inputs;
mod lifecycle;
mod list;
mod observe;
pub mod policy;
mod prepared;
mod read;
mod refusal;
mod report;
mod row;
pub(crate) mod run;
pub(crate) mod sql;
mod statements;
pub(crate) mod stop_report;
pub mod storage;
#[cfg(feature = "test-util")]
mod test_util;
mod transaction;
mod types;
pub(crate) mod usage;
mod waits;

use af_core::id::Uuid7;
use af_observability::metrics::label::durable_task::{DurableTaskOperation, DurableTaskOutcome};

use crate::{Result, run::Runs};

/// The actor prefix of a durable task's continuation turns:
/// `durable_task:<id>`.
pub(crate) const CONTINUATION_ACTOR: &str = "durable_task:";

pub use checkpoint::{CHECKPOINT_MAINTENANCE_PERIOD, CheckpointFileCaller, CheckpointFileReader};
#[cfg(feature = "test-util")]
pub use decision::LOCKED_DECISION_CALL_STATEMENT;
pub use decision::ReservedDecision;
pub use dependencies::DurableTaskDependencies;
pub use github::Github;
pub use head::HeadRefresh;
pub use head_retry::{
    HEAD_REFRESH_RETRY_INITIAL_SECS, HEAD_REFRESH_RETRY_MAX_SECS, HeadRefreshRetryOutcome,
    head_refresh_retry_delay,
};
use prepared::PreparedItem;
pub use refusal::DurableTaskRefusal;
pub use types::{
    CheckpointMaintenance, CheckpointMaintenanceCursor, DurableTaskAfter, DurableTaskBinding,
    DurableTaskBindings, DurableTaskControl, DurableTaskPage, DurableTaskRun, DurableTaskScope,
    DurableTaskSnapshot, DurableTaskStatements, DurableTaskSummary, PreparedDurableTask,
    PreparedPlan,
};
pub use waits::{DeliveredCheck, DurableTaskCheck, wait_recheck_delay};

pub use lifecycle::{DurableTaskFuture, DurableTaskLifecycle};
pub use report::{CheckpointGuard, DurableTaskReportOwner, DurableTaskSettlement, PreparedReport};
pub(crate) use report::{RunEnd, SettledTask};
pub(crate) async fn settle_report(
    connection: &mut sqlx::PgConnection,
    run: &Uuid7,
    runner: &Uuid7,
    settlement: Option<DurableTaskSettlement<'_>>,
    end: RunEnd<'_>,
) -> Result<SettledTask> {
    let judged = settlement
        .as_ref()
        .is_some_and(|settlement| settlement.stop().is_some());
    observe::measure(
        DurableTaskOperation::ReportCommit,
        report::apply(connection, run, runner, settlement, end),
        |settled| {
            settled.outcome.unwrap_or(if judged {
                DurableTaskOutcome::Blocked
            } else {
                DurableTaskOutcome::Accepted
            })
        },
    )
    .await
}

/// Task data and native dependencies; behavior is implemented by the trait.
#[derive(Debug, Clone)]
pub struct DurableTasks {
    runs: Runs,
    turns: afd_turns::Turns,
    dependencies: DurableTaskDependencies,
    manifest_cache: checkpoint::ManifestCache,
}

impl DurableTasks {
    /// The deployment's task lifetimes, carried by the run store this plane shares.
    pub(crate) fn times(&self) -> &policy::DurableTaskTimes {
        &self.runs.limits().tasks
    }

    /// Uses the same database, entropy and run authority as the fleet plane.
    #[must_use]
    pub fn new(runs: Runs, turns: afd_turns::Turns, dependencies: DurableTaskDependencies) -> Self {
        Self {
            runs,
            turns,
            dependencies,
            manifest_cache: checkpoint::ManifestCache::default(),
        }
    }

    async fn publish_changed(
        &self,
        scope: &DurableTaskScope,
        durable_task_id: &Uuid7,
        version: u64,
    ) {
        let frame = afd_api_wire::tail::TailFrame::DurableTaskChanged {
            durable_task_id: std::borrow::Cow::Borrowed(durable_task_id.as_str()),
            resource_version: version,
        };
        let subject = afd_bus::Subject::ThreadItems(scope.fleet_id.clone());
        let publication = self.runs.streams().publish_frame(&subject, &frame).await;
        afd_bus::observe_notification(&subject, publication);
    }

    /// Executes an out-of-transaction `wait_recheck` timer for a waiting PR task.
    ///
    /// # Errors
    /// Propagates datastore or GitHub read failures.
    pub async fn recheck_wait(
        &self,
        timer: &afd_cron::ClaimedTimer,
    ) -> Result<afd_cron::TimerOutcome> {
        waits::recheck_wait(self, timer).await
    }

    /// Executes a claimed `head_refresh_retry` timer, waking the task's fleet if still ready.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn handle_head_refresh_retry(
        &self,
        timer: &afd_cron::ClaimedTimer,
    ) -> Result<afd_cron::TimerOutcome> {
        head_retry::handle_retry_timer(self, timer).await
    }

    /// Reads the exact duration until the earliest checkpoint maintenance deadline, or
    /// `None` when no checkpoint maintenance work exists so the worker sleeps indefinitely.
    ///
    /// # Errors
    /// Propagates datastore failures.
    pub async fn next_checkpoint_maintenance_delay(&self) -> Result<Option<std::time::Duration>> {
        checkpoint::next_due_delay(self).await
    }
}

/// Actual parent-lock statement for API-role migration and contention proofs.
#[cfg(feature = "test-util")]
pub const DURABLE_TASK_SCOPE_LOCK_STATEMENT: &str = sql::LOCK_SCOPE;
/// Actual checkpoint parent-lock statement for API-role migration proofs.
#[cfg(feature = "test-util")]
pub const CHECKPOINT_WORKSPACE_LOCK_STATEMENT: &str = sql::LOCK_WORKSPACE;
/// Actual folded workspace + storage lock statement for API-role migration proofs.
#[cfg(feature = "test-util")]
pub const CHECKPOINT_WORKSPACE_STORAGE_LOCK_STATEMENT: &str = sql::LOCK_WORKSPACE_STORAGE;
