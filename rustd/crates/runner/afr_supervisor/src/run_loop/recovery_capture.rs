//! A boundary's save in two steps. Under the pause, the guest agent and tenant
//! are proved idle and the workspace is quiesced; the run then resumes, and the
//! publication registers, seals, uploads, writes pages and commits after it.

use std::panic::AssertUnwindSafe;

use af_core::{error_code, id::Uuid7};
use af_wire::durable_task::{CheckpointMode, DurableTaskTarget};
use afr_agent::{
    CommittedRecovery, DurableTaskRecovery, FileRecoveryPermit, RecoveryReceipt, RecoverySave,
    RecoverySkip, RecoverySnapshot, RecoveryState, TurnSnapshot,
};
use afr_engine::{Quiesced, Sandbox};
use futures_util::FutureExt as _;

use super::{
    durable_task_workspace::{is_missing_reused_base_chunk, skip_durable_task},
    quiesce::{QuiesceSource, Quiescing, quiesce_sandbox, release},
    recovery::{State, api_toolbox},
    recovery_boundary::{BoundaryOwner, Workspace},
};
use crate::{
    Result, error,
    recovery::{Capture, ChangeSource, Taken},
};

/// How a boundary's pause ended.
pub(super) enum Quiescence<'a> {
    /// The save is answered already: it skipped, or failed.
    Answered(afr_agent::Result<RecoverySave>),
    /// The run may resume; this publishes after it.
    Publish(Box<Publish<'a>>),
}

/// A save whose run resumed, waiting to publish.
pub(super) struct Publish<'a> {
    /// The runner's file capacity, held until the publication ends.
    _reservation: Option<FileRecoveryPermit>,
    state: RecoveryState,
    files: Option<Box<dyn Quiesced + 'a>>,
    taken: Taken,
    recovery: Option<&'a State>,
    /// Whether the run can do without this save: its commands go once.
    optional: bool,
}

impl<'a> BoundaryOwner<'a, '_> {
    /// Everything a save does under the pause; no daemon call runs here.
    pub(super) async fn quiesce(&self, snapshot: RecoverySnapshot) -> Quiescence<'a> {
        if snapshot.run_id != self.run.ids.run.as_str()
            || snapshot.turn_id != self.run.payload.event.turn_id
            || snapshot.fencing_token != self.run.payload.fencing_token
        {
            self.run.interrupt.cancel();
            return Quiescence::Answered(Err(afr_agent::Error::checkpoint(error::config(
                "capture belongs to a different run, event or fence",
            ))));
        }
        match AssertUnwindSafe(Box::pin(self.quiesce_ready(snapshot)))
            .catch_unwind()
            .await
        {
            Ok(Ok(quiesced)) => quiesced,
            Ok(Err(failure)) => Quiescence::Answered(Err(self.failed(failure))),
            Err(_panic) => {
                Quiescence::Answered(Err(self.failed(error::config("live capture panicked"))))
            }
        }
    }

    async fn quiesce_ready(&self, mut snapshot: RecoverySnapshot) -> Result<Quiescence<'a>> {
        let reservation = snapshot.file_permit.take();
        let (sandbox, recovery): (&'a dyn Sandbox, _) = match self.workspace {
            Workspace::ApiOnly => {
                if matches!(&snapshot.state, RecoveryState::DurableTask(task)
                    if !matches!(task.task.target, DurableTaskTarget::ApiOnly))
                {
                    return Err(error::config("file capture requires a ready sandbox"));
                }
                return Ok(Quiescence::Publish(Box::new(Publish {
                    _reservation: reservation,
                    state: snapshot.state,
                    files: None,
                    taken: Taken::without_sandbox(api_toolbox()),
                    recovery: None,
                    optional: snapshot.optional,
                })));
            }
            Workspace::Building { cell, recovery } => match cell.get() {
                Some(sandbox) => (sandbox.as_ref(), recovery),
                None => return Ok(skipped(RecoverySkip::WorkspaceBuilding)),
            },
        };
        // A sandbox whose root is not our toolbox is one no checkpoint records.
        let Some(taken) = Taken::in_sandbox(sandbox.environment()) else {
            return Ok(skipped(RecoverySkip::Unavailable));
        };
        let parent = self.parent(&snapshot.state, recovery.get())?;
        let spools = self.run.lessee.staging.root();
        let quiesce = afr_engine::quiesce_workspace(sandbox, spools, parent.as_ref());
        let quiesce_started = std::time::Instant::now();
        let quiescing = quiesce_sandbox(sandbox, quiesce).await?;
        let quiesce_ms = u64::try_from(quiesce_started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let quiesce = match quiescing {
            Quiescing::Skipped(reason) => return Ok(skipped(reason)),
            Quiescing::Quiesced(quiesce) => quiesce,
        };
        let run_id = self.run.ids.run.as_str();
        tracing::info!(event = "checkpoint_quiesce_measured", run_id, quiesce_ms);
        Ok(Quiescence::Publish(Box::new(Publish {
            _reservation: reservation,
            state: snapshot.state,
            taken,
            files: Some(quiesce),
            recovery: recovery.get(),
            optional: snapshot.optional,
        })))
    }

    /// The generation or retained base walk the owner holds: what the quiesce
    /// reads only the changes since. None reads the whole workspace.
    fn parent(&self, state: &RecoveryState, recovery: Option<&State>) -> Result<Option<Uuid7>> {
        match state {
            RecoveryState::DurableTask(task) => {
                if let Some(committed) = task.task.checkpoint_id.as_deref() {
                    let committed = Uuid7::parse(committed)?;
                    return Ok(self
                        .lineage
                        .as_ref()
                        .filter(|lineage| *lineage.head() == committed)
                        .map(|lineage| lineage.head().clone()));
                }
                Ok(recovery
                    .and_then(|state| state.base_walk_for(&task.task))
                    .map(|lineage| lineage.head().clone()))
            }
            RecoveryState::Turn(_) => Ok(self.turn.parent().cloned()),
        }
    }

    /// The whole save at once, quiesce then publication, as a test drives it.
    #[cfg(test)]
    pub(super) async fn capture(
        &mut self,
        snapshot: RecoverySnapshot,
    ) -> afr_agent::Result<RecoverySave> {
        match self.quiesce(snapshot).await {
            Quiescence::Answered(saved) => saved,
            Quiescence::Publish(publish) => self.publish(publish).await,
        }
    }

    /// Everything a save does after the run resumed.
    pub(super) async fn publish(
        &mut self,
        publish: Box<Publish<'a>>,
    ) -> afr_agent::Result<RecoverySave> {
        let published = Box::pin(self.publish_files(publish));
        let saved = match AssertUnwindSafe(published).catch_unwind().await {
            Ok(saved) => saved,
            Err(_panic) => Err(error::config("checkpoint publication panicked")),
        };
        saved.map_err(|failure| self.failed(failure))
    }

    async fn publish_files(&mut self, publish: Box<Publish<'a>>) -> Result<RecoverySave> {
        let Publish {
            _reservation,
            state,
            files,
            taken,
            recovery,
            optional,
        } = *publish;
        let Some(quiesce) = files else {
            return self
                .publish_state(state, None, &taken, (recovery, optional))
                .await;
        };
        let retry_task = match &state {
            RecoveryState::DurableTask(task) => Some(task.clone()),
            RecoveryState::Turn(_) => None,
        };
        let source = QuiesceSource(&*quiesce);
        let saved = self
            .publish_state(state, Some(&source), &taken, (recovery, optional))
            .await;
        release(quiesce, committed(&saved).as_ref()).await;
        if let Err(ref failure) = saved
            && is_missing_reused_base_chunk(failure)
            && let Some(task) = retry_task
            && let Workspace::Building { cell, .. } = self.workspace
            && let Some(sandbox) = cell.get()
            && recovery.and_then(|s| s.base_walk_for(&task.task)).is_some()
        {
            let scope = Uuid7::parse(&self.run.payload.event.workspace_id)?;
            let digest = af_core::etag::sha256_hex(&task.history);
            let captured = self
                .run
                .capture_task_quiesce(
                    sandbox.as_ref(),
                    recovery,
                    &scope,
                    &taken,
                    &task.task,
                    task.history,
                    None,
                    &self.stop,
                )
                .await;
            return self.durable_task_outcome(captured, digest);
        }
        saved
    }

    async fn publish_state(
        &mut self,
        state: RecoveryState,
        source: Option<&dyn ChangeSource>,
        taken: &Taken,
        (recovery, optional): (Option<&State>, bool),
    ) -> Result<RecoverySave> {
        match state {
            RecoveryState::DurableTask(task) => {
                self.publish_durable_task(task, source, taken, recovery)
                    .await
            }
            RecoveryState::Turn(turn) => self.publish_turn(turn, source, optional).await,
        }
    }

    /// Stops the run on a failure no skip covers, and says so.
    fn failed(&self, failure: crate::Error) -> afr_agent::Error {
        self.run.interrupt.cancel();
        tracing::warn!(event = "run_checkpoint_owner_failed", error_code = %failure.code());
        afr_agent::Error::checkpoint(failure)
    }

    async fn publish_turn(
        &mut self,
        turn: TurnSnapshot,
        source: Option<&dyn ChangeSource>,
        optional: bool,
    ) -> Result<RecoverySave> {
        let result = self.turn.capture(turn, source, &self.stop, optional).await;
        match result {
            Ok(descriptor) => Ok(RecoverySave::Committed(Box::new(RecoveryReceipt {
                run_id: self.run.ids.run.to_string(),
                turn_id: self.run.payload.event.turn_id.to_string(),
                fencing_token: self.run.payload.fencing_token,
                checkpoint: CommittedRecovery::Turn(descriptor),
            }))),
            Err(failure) if failure.code() == error_code::RUN_CHECKPOINT_LIMIT => {
                Ok(RecoverySave::Skipped(RecoverySkip::Limit))
            }
            // A setting, not an outage: the run says so once and stops asking.
            Err(failure) if failure.code() == error_code::RUN_CHECKPOINT_UNCONFIGURED => {
                Ok(RecoverySave::Skipped(RecoverySkip::Unconfigured))
            }
            Err(failure)
                if failure.is_retryable()
                    || matches!(
                        failure.code(),
                        error_code::RUN_CHECKPOINT_UNAVAILABLE
                            | error_code::RUN_CHECKPOINT_CONFLICT
                    ) =>
            {
                Ok(RecoverySave::Skipped(RecoverySkip::Unavailable))
            }
            Err(failure) => Err(failure),
        }
    }

    async fn publish_durable_task(
        &mut self,
        task: DurableTaskRecovery,
        source: Option<&dyn ChangeSource>,
        taken: &Taken,
        state: Option<&State>,
    ) -> Result<RecoverySave> {
        let scope = Uuid7::parse(&self.run.payload.event.workspace_id)?;
        let digest = af_core::etag::sha256_hex(&task.history);
        let active_lineage = self
            .lineage
            .as_ref()
            .filter(|lineage| task.task.checkpoint_id.as_deref() == Some(lineage.head().as_str()))
            .or_else(|| state?.base_walk_for(&task.task));
        let base_paths = state.map_or_else(Vec::new, |state| state.base_paths.clone());
        let captured = Capture {
            plane: &self.run.lessee.plane,
            transfers: &self.run.lessee.recovery.transfers,
            run: &self.run.ids.run,
            workspace: &scope,
            fence: self.run.payload.fencing_token,
            task: &task.task,
            taken,
            mode: CheckpointMode::Incremental,
            base: state.and_then(|state| state.base.as_ref()),
            stop: &self.stop,
            lineage: active_lineage,
            slot: None,
        }
        .run_over(source, task.history, base_paths)
        .await;
        self.durable_task_outcome(captured, digest)
    }

    fn durable_task_outcome(
        &mut self,
        captured: Result<(
            af_wire::durable_task::CheckpointPlan,
            Option<crate::recovery::Lineage>,
        )>,
        digest: String,
    ) -> Result<RecoverySave> {
        match captured {
            Ok((plan, lineage)) => {
                self.lineage = lineage;
                Ok(RecoverySave::Committed(Box::new(RecoveryReceipt {
                    run_id: self.run.ids.run.to_string(),
                    turn_id: self.run.payload.event.turn_id.to_string(),
                    fencing_token: self.run.payload.fencing_token,
                    checkpoint: CommittedRecovery::DurableTask {
                        checkpoint_id: plan.checkpoint_id,
                        generation: plan.generation,
                        history_digest: digest,
                    },
                })))
            }
            Err(failure) => skip_durable_task(failure),
        }
    }
}

/// The generation a save committed, which its quiesce is released as; none for
/// a save that skipped or failed.
fn committed(saved: &Result<RecoverySave>) -> Option<Uuid7> {
    let Ok(RecoverySave::Committed(receipt)) = saved else {
        return None;
    };
    let id = match &receipt.checkpoint {
        CommittedRecovery::Turn(descriptor) => descriptor.checkpoint_id.0.as_str(),
        CommittedRecovery::DurableTask { checkpoint_id, .. } => checkpoint_id.as_str(),
    };
    Uuid7::parse(id).ok()
}

const fn skipped(reason: RecoverySkip) -> Quiescence<'static> {
    Quiescence::Answered(Ok(RecoverySave::Skipped(reason)))
}
