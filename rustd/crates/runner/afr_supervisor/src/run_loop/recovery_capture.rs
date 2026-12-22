//! A boundary's save in two steps. Under the pause, the guest agent and tenant
//! are proved idle and the workspace is quiesced; the run then resumes, and the
//! publication registers, seals, uploads, writes pages and commits after it.

use std::collections::BTreeSet;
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
    durable_task_workspace::{committed_save, durable_task_receipt, is_missing_reused_base_chunk},
    quiesce::{QuiesceSource, Quiescing, quiesce_sandbox, release},
    recovery::{State, api_toolbox},
    recovery_boundary::{BoundaryOwner, Workspace},
};
use crate::{
    Result, error,
    recovery::{BuildCachePolicy, Capture, ChangeSource, Taken, tracked_paths},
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
    tracked: BTreeSet<String>,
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
                    tracked: BTreeSet::new(),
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
        let tracked = match &snapshot.state {
            RecoveryState::DurableTask(task) if self.run.lessee.recovery.build_cache.enabled => {
                let base_paths = recovery
                    .get()
                    .and_then(State::durable_task)
                    .map_or(&[][..], |s| s.base_paths.as_slice());
                tracked_paths(sandbox, &task.task, base_paths).await
            }
            _ => BTreeSet::new(),
        };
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
            tracked,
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
            tracked,
            optional,
        } = *publish;
        let Some(quiesce) = files else {
            return self
                .publish_state(state, None, &taken, (recovery, &tracked, optional))
                .await;
        };
        let retry_task = match &state {
            RecoveryState::DurableTask(task) => Some(task.clone()),
            RecoveryState::Turn(_) => None,
        };
        let source = QuiesceSource(&*quiesce);
        let saved = self
            .publish_state(state, Some(&source), &taken, (recovery, &tracked, optional))
            .await;
        release(quiesce, committed_save(&saved).as_ref()).await;
        if let Err(ref failure) = saved
            && is_missing_reused_base_chunk(failure)
            && let Some(task) = retry_task
            && let Workspace::Building { cell, .. } = self.workspace
            && let Some(sandbox) = cell.get()
            && let Some(task_recovery) = recovery.and_then(State::durable_task)
            && task_recovery.base_walk_for(&task.task).is_some()
        {
            return self
                .run
                .retry_reused_base_capture(
                    sandbox.as_ref(),
                    Some(task_recovery),
                    &taken,
                    task,
                    &self.stop,
                    &mut self.lineage,
                )
                .await;
        }
        saved
    }

    async fn publish_state(
        &mut self,
        state: RecoveryState,
        source: Option<&dyn ChangeSource>,
        taken: &Taken,
        (recovery, tracked, optional): (Option<&State>, &BTreeSet<String>, bool),
    ) -> Result<RecoverySave> {
        match state {
            RecoveryState::DurableTask(task) => {
                self.publish_durable_task(task, source, taken, recovery, tracked)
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
            Err(failure) if is_ownership_loss(failure.code()) => Err(failure),
            // Optional mid-run crash recovery on an ordinary turn must never kill
            // a healthy live turn; log and continue without a crash checkpoint.
            Err(failure) => {
                let error_code = failure.code().as_str();
                tracing::warn!(
                    event = "turn_checkpoint_save_degraded",
                    run_id = self.run.ids.run.as_str(),
                    error_code,
                    "ordinary mid-run checkpoint failed; continuing live turn"
                );
                Ok(RecoverySave::Skipped(RecoverySkip::Unavailable))
            }
        }
    }

    async fn publish_durable_task(
        &mut self,
        task: DurableTaskRecovery,
        source: Option<&dyn ChangeSource>,
        taken: &Taken,
        state: Option<&State>,
        tracked: &BTreeSet<String>,
    ) -> Result<RecoverySave> {
        let task_state = state.and_then(State::durable_task);
        let scope = Uuid7::parse(&self.run.payload.event.workspace_id)?;
        let digest = af_core::etag::sha256_hex(&task.history);
        let active_lineage = self
            .lineage
            .as_ref()
            .filter(|lineage| task.task.checkpoint_id.as_deref() == Some(lineage.head().as_str()))
            .or_else(|| task_state?.base_walk_for(&task.task));
        let base_paths = task_state.map_or_else(Vec::new, |state| state.base_paths.clone());
        let build_cache = source.map(|_| BuildCachePolicy {
            settings: &self.run.lessee.recovery.build_cache,
            tracked,
        });
        let captured = Capture {
            plane: &self.run.lessee.plane,
            transfers: &self.run.lessee.recovery.transfers,
            run: &self.run.ids.run,
            workspace: &scope,
            fence: self.run.payload.fencing_token,
            task: &task.task,
            taken,
            mode: CheckpointMode::Incremental,
            base: task_state.and_then(|state| state.base.as_ref()),
            stop: &self.stop,
            lineage: active_lineage,
            slot: None,
            build_cache,
        }
        .run_over(source, task.history, base_paths)
        .await;
        durable_task_receipt(
            &self.run.ids.run,
            &self.run.payload.event.turn_id,
            self.run.payload.fencing_token,
            captured,
            digest,
            &mut self.lineage,
        )
    }
}

const fn skipped(reason: RecoverySkip) -> Quiescence<'static> {
    Quiescence::Answered(Ok(RecoverySave::Skipped(reason)))
}

fn is_ownership_loss(code: error_code::ErrorCode) -> bool {
    matches!(
        code,
        error_code::RUN_INVALID_RUNNER_TOKEN
            | error_code::RUN_STALE_FENCING_TOKEN
            | error_code::RUN_NOT_FOUND
            | error_code::RUN_LOST
            | error_code::RUN_CANCELLED
    )
}
