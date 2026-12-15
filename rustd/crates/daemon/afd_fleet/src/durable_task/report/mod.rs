//! Task state joins the existing report transaction before its thread is released.

mod checkpoint;
mod evidence;
mod prepare;
mod settle;

pub use checkpoint::CheckpointGuard;

use super::{
    DurableTaskFuture, DurableTaskRun, DurableTaskScope, DurableTaskSnapshot, DurableTasks,
    HeadRefresh,
    continuation::Continuation,
    github::{BoundPr, LiveHead, Reader, status::Snapshot},
};
use af_core::id::Uuid7;
use af_wire::{
    durable_task::{DurableTaskDisposition, DurableTaskReport, DurableTaskState},
    report::ReportRequest,
};

/// Native report preparation; HTTP cannot construct a semantic permit.
pub trait DurableTaskReportOwner: std::fmt::Debug + Send + Sync {
    /// Read recorded decisions and current dependency evidence outside the report transaction.
    fn prepare_report<'a>(
        &'a self,
        run: DurableTaskRun<'a>,
        input: &'a ReportRequest<'a>,
    ) -> DurableTaskFuture<'a, Option<PreparedReport>>;

    /// Check a ready pull-request task's live head before issuing its next run.
    fn refresh_head<'a>(
        &'a self,
        scope: DurableTaskScope,
        durable_task_id: Uuid7,
        approved: &'a crate::policy::approved::Approved,
    ) -> DurableTaskFuture<'a, HeadRefresh> {
        let _ = (scope, durable_task_id, approved);
        Box::pin(async { Ok(HeadRefresh::Proceed) })
    }

    /// Schedule bounded exponential retry backoff after transient `HeadRefresh::Unavailable`,
    /// transitioning the task to `blocked` once retries exhaust (`M266_001` §4).
    fn schedule_head_refresh_retry(
        &self,
        scope: DurableTaskScope,
        durable_task_id: Uuid7,
        now: jiff::Timestamp,
    ) -> DurableTaskFuture<'_, super::HeadRefreshRetryOutcome> {
        let _ = (scope, durable_task_id, now);
        Box::pin(async { Ok(super::HeadRefreshRetryOutcome::Skipped) })
    }
}

/// Immutable native preparation with no credential or model-selected authority.
#[derive(Debug)]
pub struct PreparedReport {
    tasks: DurableTasks,
    run_id: Uuid7,
    runner_id: Uuid7,
    durable_task_id: Uuid7,
    scope: DurableTaskScope,
    snapshot: DurableTaskSnapshot,
    input: Option<DurableTaskReport>,
    target: Option<BoundPr>,
    dependency: Option<Snapshot>,
    /// The credential that read `dependency`, for the read after a wait is armed.
    reader: Option<Reader>,
    wake: Option<Continuation>,
    /// Why the goal check stopped the task, for a `Blocked` naming its call.
    stop: Option<af_wire::decision::GoalStop>,
    /// When the pull request moved during a failed or stopped run, restarts ready on the new head.
    restart_on_moved_head: bool,
    /// Pending target update discovered at report preparation (`(expected_head, live_head)`).
    moved_head: Option<(String, LiveHead)>,
}

impl DurableTaskReportOwner for DurableTasks {
    fn prepare_report<'a>(
        &'a self,
        run: DurableTaskRun<'a>,
        input: &'a ReportRequest<'a>,
    ) -> DurableTaskFuture<'a, Option<PreparedReport>> {
        let future: DurableTaskFuture<'a, Option<PreparedReport>> = match &input.durable_task {
            Some(task) => Box::pin(prepare::prepare(self, run, task)),
            None => Box::pin(prepare::prepare_moved_head(self, run, input)),
        };
        Box::pin(super::observe::measure(
            af_observability::metrics::label::durable_task::DurableTaskOperation::ReportPrepare,
            future,
            |prepared| {
                if prepared.is_some() {
                    af_observability::metrics::label::durable_task::DurableTaskOutcome::Accepted
                } else {
                    af_observability::metrics::label::durable_task::DurableTaskOutcome::Unavailable
                }
            },
        ))
    }

    fn refresh_head<'a>(
        &'a self,
        scope: DurableTaskScope,
        durable_task_id: Uuid7,
        approved: &'a crate::policy::approved::Approved,
    ) -> DurableTaskFuture<'a, HeadRefresh> {
        Box::pin(
            async move { super::head::refresh(self, &scope, &durable_task_id, approved).await },
        )
    }

    fn schedule_head_refresh_retry(
        &self,
        scope: DurableTaskScope,
        durable_task_id: Uuid7,
        now: jiff::Timestamp,
    ) -> DurableTaskFuture<'_, super::HeadRefreshRetryOutcome> {
        Box::pin(async move {
            super::head_retry::schedule_retry(self, &scope, &durable_task_id, now).await
        })
    }
}

/// One report's prepared turn borrows its native continuation until commit.
#[derive(Debug)]
pub struct DurableTaskSettlement<'a> {
    plan: &'a PreparedReport,
    turn: Option<afd_turns::PreparedTurn<'a>>,
}

impl DurableTaskSettlement<'_> {
    /// Why the goal check stopped the task, when it did.
    #[must_use]
    pub(crate) const fn stop(&self) -> Option<af_wire::decision::GoalStop> {
        self.plan.stop
    }
}

impl PreparedReport {
    /// Prepare the continuation turn before the report takes host/thread/task locks.
    pub(crate) async fn settlement(&self) -> crate::Result<DurableTaskSettlement<'_>> {
        let turn = match &self.wake {
            Some(wake) => Some(self.tasks.turns.prepare(wake.turn()).await?),
            None => None,
        };
        Ok(DurableTaskSettlement { plan: self, turn })
    }
    pub(crate) async fn announce(&self) {
        let id = &self.durable_task_id;
        if let Ok(snapshot) = super::read::read(&self.tasks, &self.scope, id).await {
            if snapshot.context.state == DurableTaskState::Ready
                && Some(snapshot.context.generation)
                    == self.snapshot.context.generation.checked_add(1)
                && let Some(wake) = &self.wake
            {
                wake.confirm(&self.tasks).await;
            }
            self.tasks
                .publish_changed(&self.scope, id, snapshot.resource_version)
                .await;
            super::checkpoint::wake_maintenance(&self.tasks.runs.streams()).await;
            // A WAIT, and a stop that read its published head, armed a wait.
            let armed = snapshot.dependency.as_ref().is_some_and(|wait| wait.active)
                && matches!(
                    (
                        snapshot.context.state,
                        self.input.as_ref().map(|input| input.disposition)
                    ),
                    (DurableTaskState::Waiting, Some(_))
                        | (
                            DurableTaskState::Blocked,
                            Some(DurableTaskDisposition::Blocked)
                        )
                );
            if armed
                && Some(snapshot.context.generation)
                    == self.snapshot.context.generation.checked_add(1)
            {
                let subject = afd_bus::Subject::TimersWake;
                let publication = self.tasks.runs.streams().publish(&subject, "").await;
                afd_bus::observe_notification(&subject, publication);
                self.recheck(snapshot.context.generation).await;
            }
        }
    }

    /// The checks read on the bound pull request, while it is open at the
    /// head the task holds; none when either was not read or they differ.
    fn open_at_head(&self) -> Option<(&Snapshot, &BoundPr)> {
        self.dependency
            .as_ref()
            .zip(self.target.as_ref())
            .filter(|(status, target)| status.open && status.head == target.head)
    }

    /// Reads the head once more after this report armed its wait. A check
    /// that finished between the report's first read and the arming commit
    /// was delivered while no wait was armed, so this read stands in for that
    /// delivery and wakes the task once the head's checks settle.
    async fn recheck(&self, generation: u64) {
        let (Some(github), Some(reader), Some((saved, target))) = (
            self.tasks.dependencies.github.as_ref(),
            self.reader.clone(),
            self.open_at_head(),
        ) else {
            return;
        };
        let id = &self.durable_task_id;
        let woke = match github.resumed_read(reader).status(target).await {
            Ok(status) if !saved.wait_settled(target) && status.wait_settled(target) => {
                super::waits::on_recheck(&self.tasks, &self.scope, id, target, generation).await
            }
            Ok(_) => Ok(false),
            Err(fault) => Err(fault),
        };
        if let Err(fault) = woke {
            // The next delivery for this head still wakes the task.
            tracing::warn!(event = "dt_wait_recheck_failed", durable_task_id = id.as_str(), error_code = %fault.code());
        }
    }
}

pub(crate) use settle::{SettledTask, apply};
