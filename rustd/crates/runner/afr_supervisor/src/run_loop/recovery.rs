//! Sandbox build and quiescence own recovery; the model sees only authenticated history.

use af_core::id::Uuid7;
use af_wire::durable_task::{
    CheckpointMode, CheckpointPlan, DurableTaskDisposition, DurableTaskTarget,
};
use afr_agent::{DurableTaskRecovery, PreparedDurableTask, ResultOutcome};
use afr_engine::{Quiesced, Sandbox};
use zeroize::Zeroizing;

use super::{
    Run, build::Build, durable_task_workspace::is_missing_reused_base_chunk,
    quiesce::prove_quiescent,
};
use crate::{
    Result, error,
    recovery::{Capture, FileSlot, Lineage, Restore, Taken},
    report::Ending,
};

/// What a person reads after a question whose run could not be saved.
const UNSAVED: &str =
    "This task's latest progress could not be saved, so some of it may be done again.";

#[derive(Debug, Default)]
pub(super) struct DurableTaskState {
    pub(super) history: Option<DurableTaskRecovery>,
    pub(super) base: Option<CheckpointPlan>,
    pub(super) base_paths: Vec<String>,
    pub(super) base_walk: Option<(String, Lineage)>,
    pub(super) saved: Option<Lineage>,
}

impl DurableTaskState {
    pub(super) fn base_walk_for(
        &self,
        task: &af_wire::durable_task::DurableTaskContext<'_>,
    ) -> Option<&Lineage> {
        if task.checkpoint_id.is_some() {
            return None;
        }
        let DurableTaskTarget::ExistingPr { head, .. } = &task.target else {
            return None;
        };
        self.base_walk
            .as_ref()
            .filter(|(oid, _)| oid == head)
            .map(|(_, l)| l)
    }
}

/// Mutually exclusive recovery owner: durable task vs ordinary turn continuation.
#[derive(Debug)]
pub(super) enum State {
    DurableTask(Box<DurableTaskState>),
    Turn(Box<afr_agent::TurnRecovery>),
}

impl State {
    pub(super) const fn is_durable_task(&self) -> bool {
        matches!(self, Self::DurableTask(_))
    }
    pub(super) fn durable_task(&self) -> Option<&DurableTaskState> {
        match self {
            Self::DurableTask(task) => Some(task),
            Self::Turn(_) => None,
        }
    }
    pub(super) fn ended_on(mut self, saved: Option<Lineage>) -> Self {
        if let Self::DurableTask(task) = &mut self
            && saved.is_some()
        {
            task.saved = saved;
        }
        self
    }
    pub(super) fn base_walk_for(
        &self,
        task: &af_wire::durable_task::DurableTaskContext<'_>,
    ) -> Option<&Lineage> {
        self.durable_task()?.base_walk_for(task)
    }
}

pub(super) fn api_toolbox() -> String {
    af_core::etag::sha256_hex(b"agentsfleet.api-only-recovery.v1")
}

impl Run<'_> {
    pub(super) async fn prepare_recovery(
        &self,
        sandbox: &dyn Sandbox,
        build: &Build<'_>,
    ) -> Result<()> {
        if self.payload.turn_resume.is_some() {
            return self.prepare_turn_recovery(sandbox, build).await;
        }
        let Some(prepared) = build.prepared_durable_task else {
            return Ok(());
        };
        let task = prepared
            .inputs
            .current_durable_task
            .as_ref()
            .ok_or_else(|| error::config("durable workspace has no native task"))?;
        let taken = Taken::in_sandbox(sandbox.environment())
            .ok_or_else(|| error::config("sandbox has no verified recovery toolbox"))?;
        let scope = Uuid7::parse(&self.payload.event.workspace_id)?;
        // Held until the workspace is ready: it bounds the restores and
        // checkouts the host runs at once. A base capture gives it back while
        // it only waits for another task to save that base.
        let slot = if task.checkpoint_id.is_some()
            || matches!(task.target, DurableTaskTarget::ExistingPr { .. })
        {
            Some(FileSlot::take(&self.lessee.recovery, build.stop).await?)
        } else {
            None
        };
        // A failure is a failed build; teardown owns the entire sandbox, so
        // no partially restored guest agent enters the slot.
        prove_quiescent(sandbox).await?;
        let state: State = self
            .native_workspace(task, sandbox, &scope, &taken, slot.as_ref())
            .await?;
        if build.recovery.set(state).is_err() {
            return Err(error::config("sandbox recovery was prepared twice"));
        }
        Ok(())
    }

    pub(super) async fn recover_without_sandbox(
        &self,
        prepared: Option<&PreparedDurableTask>,
    ) -> Result<Option<DurableTaskRecovery>> {
        let Some(task) =
            prepared.and_then(|prepared| prepared.inputs.current_durable_task.as_ref())
        else {
            return Ok(None);
        };
        if task.checkpoint_id.is_none() {
            return Ok(None);
        }
        if !matches!(task.target, DurableTaskTarget::ApiOnly) {
            return Err(error::config("repository recovery requires a sandbox"));
        }
        let scope = Uuid7::parse(&self.payload.event.workspace_id)?;
        let _permit = self.lessee.recovery.file(&self.interrupt).await?;
        let restored = Restore {
            plane: &self.lessee.plane,
            transfers: &self.lessee.recovery.transfers,
            run: &self.ids.run,
            workspace: &scope,
            fence: self.payload.fencing_token,
            task,
            stop: &self.interrupt,
        }
        .run(None)
        .await?;
        Ok(Some(recovered_history(
            task,
            &restored.plan,
            &restored.history,
        )))
    }

    /// Saves a finished task's workspace and history as one checkpoint,
    /// through the quiesce a boundary's save takes: a delta on the task's
    /// last save when this run committed it and it is the task's current
    /// checkpoint, the whole workspace otherwise.
    pub(super) async fn capture_final(
        &self,
        sandbox: &dyn Sandbox,
        state: Option<&State>,
        ending: &mut Ending,
    ) {
        let result: Result<()> = async {
            let Ending::Ran { output, .. } = ending else {
                return Ok(());
            };
            let Some(recovery) = output.recovery.as_ref() else {
                return Ok(());
            };
            prove_quiescent(sandbox).await?;
            let state = state
                .and_then(State::durable_task)
                .ok_or_else(|| error::config("task workspace has no recovery owner"))?;
            let taken = Taken::in_sandbox(sandbox.environment())
                .ok_or_else(|| error::config("task toolbox is unavailable for capture"))?;
            let scope = Uuid7::parse(&self.payload.event.workspace_id)?;
            let lineage = state
                .saved
                .as_ref()
                .filter(|lineage| {
                    recovery.task.checkpoint_id.as_deref() == Some(lineage.head().as_str())
                })
                .or_else(|| state.base_walk_for(&recovery.task));
            let saved = self
                .capture_task_quiesce(
                    sandbox,
                    Some(state),
                    &scope,
                    &taken,
                    &recovery.task,
                    recovery.history.clone(),
                    lineage,
                    &self.interrupt,
                )
                .await;
            let (saved, _) = match saved {
                Err(ref failure)
                    if lineage.is_some_and(Lineage::is_base_walk)
                        && is_missing_reused_base_chunk(failure) =>
                {
                    self.capture_task_quiesce(
                        sandbox,
                        Some(state),
                        &scope,
                        &taken,
                        &recovery.task,
                        recovery.history.clone(),
                        None,
                        &self.interrupt,
                    )
                    .await?
                }
                other => other?,
            };
            if let Some(report) = output.task.as_mut() {
                report.checkpoint_id = Some(saved.checkpoint_id);
            }
            output.recovery = None;
            Ok(())
        }
        .await;
        if let Err(failure) = result {
            capture_failed(ending, &failure);
        }
    }

    pub(super) async fn capture_without_sandbox(&self, ending: &mut Ending) {
        if self.interrupt.is_cancelled() {
            capture_unavailable(ending);
            return;
        }
        let result: Result<()> = async {
            let Ending::Ran { output, .. } = ending else {
                return Ok(());
            };
            let Some(recovery) = output.recovery.as_ref() else {
                return Ok(());
            };
            if !matches!(recovery.task.target, DurableTaskTarget::ApiOnly) {
                return Err(error::config("repository capture has no sandbox"));
            }
            let _reservation = self.lessee.recovery.file(&self.interrupt).await?;
            let scope = Uuid7::parse(&self.payload.event.workspace_id)?;
            let taken = Taken::without_sandbox(api_toolbox());
            let saved = Capture {
                plane: &self.lessee.plane,
                transfers: &self.lessee.recovery.transfers,
                run: &self.ids.run,
                workspace: &scope,
                fence: self.payload.fencing_token,
                task: &recovery.task,
                taken: &taken,
                mode: CheckpointMode::Incremental,
                base: None,
                stop: &self.interrupt,
                lineage: None,
                slot: None,
                build_cache: None,
            }
            .run(None, recovery.history.clone(), Vec::new())
            .await?;
            if let Some(report) = output.task.as_mut() {
                report.checkpoint_id = Some(saved.checkpoint_id);
            }
            output.recovery = None;
            Ok(())
        }
        .await;
        if let Err(failure) = result {
            capture_failed(ending, &failure);
        }
    }
}

fn capture_failed(ending: &mut Ending, failure: &crate::Error) {
    tracing::warn!(event = "task_checkpoint_failed", error_code = %failure.code());
    capture_unavailable(ending);
}

pub(super) fn capture_unavailable(ending: &mut Ending) {
    if let Ending::Ran { output, .. } = ending {
        if output.task.is_none() && output.recovery.is_none() {
            return;
        }
        if let Some(task) = output.task.as_mut() {
            task.disposition = DurableTaskDisposition::Blocked;
            task.decision_call_id = None;
            task.checkpoint_id = None;
        }
        output.recovery = None;
        // The person is asked what the run asked, in its words: a save before
        // this one may hold the question, and would take their reply as its
        // answer. A run that waits goes on only when they reply.
        output.result.content = if output.result.outcome == ResultOutcome::Waiting {
            format!("{}\n\n{UNSAVED}", output.result.content).into()
        } else {
            "The task is blocked because its durable state could not be saved. No automatic continuation was authorized.".into()
        };
    }
}

/// A restored history carries the cursors authenticated by its saved manifest.
pub(super) fn recovered_history(
    task: &af_wire::durable_task::DurableTaskContext<'static>,
    plan: &CheckpointPlan,
    history: &af_crypto::secret::SecretBytes,
) -> DurableTaskRecovery {
    let mut task = task.clone();
    task.covered_input_sequence = plan.covered_input_sequence;
    task.confirmed_effect_watermark = plan.effect_watermark;
    DurableTaskRecovery {
        task,
        history: Zeroizing::new(history.expose().to_vec()),
        moved_head: None,
    }
}

#[cfg(test)]
#[path = "tests/recovery/ownership.rs"]
mod ownership_tests;

/// Holds `sandbox`'s workspace for a task save against `parent`, spooled under `spools`.
pub(super) async fn quiesce_task<'a>(
    sandbox: &'a dyn Sandbox,
    spools: &'a std::path::Path,
    parent: Option<&Uuid7>,
) -> Result<Box<dyn Quiesced + 'a>> {
    afr_engine::quiesce_workspace(sandbox, spools, parent)
        .await
        .map_err(|source| error::boundary("the task's workspace could not be held", source))
}

/// The generation `plan` committed, or none for a save that failed.
pub(super) fn committed(plan: Option<&CheckpointPlan>) -> Option<Uuid7> {
    Uuid7::parse(&plan?.checkpoint_id).ok()
}
