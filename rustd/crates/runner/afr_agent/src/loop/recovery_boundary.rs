//! Restore and capture keep the private root, memory and the run's children
//! together: the children ride the root's drive state.

use af_secrets::Scrub;
use af_wire::{
    durable_task::DurableTaskContext,
    run::{EarlierCall, TurnWorkspace},
};
use afr_memory::Loaded;
use guffbolt::{DriveState, Message, agents::Pause};

use super::{Ending, Harness, recovery_receipt::Owner};
use crate::{
    DurableTaskRecovery, RecoverySkip, RecoverySnapshot, RecoveryState, Result, TurnSnapshot,
    engine::{AgentRun, RootRecovery},
    error::recovery_invalid,
};

pub(super) struct RootSetup<'run> {
    pub(super) opening: Vec<Message>,
    pub(super) state: Option<RootRecovery>,
    pub(super) memory: Loaded<'run>,
}

pub(super) fn prepare_root<'run>(
    run: &AgentRun<'run>,
    scrub: &Scrub,
    mut opening: Vec<Message>,
    message: &str,
    image_input: bool,
) -> Result<RootSetup<'run>> {
    if (run.recovered_durable_task.is_some() && run.recovered_turn.is_some())
        || (run.run.turn_resume.is_some() && run.recovered_turn.is_none())
    {
        return Err(recovery_invalid(
            "assigned recovery has no single complete restore owner",
        ));
    }
    let mut state = if let Some(recovered) = run.recovered_durable_task {
        let current = run
            .prepared_durable_task
            .and_then(|p| p.inputs.current_durable_task.as_ref())
            .ok_or_else(|| recovery_invalid("recovered history has no current native task"))?;
        Some(DurableTaskRecovery::restore(
            &recovered.history,
            current,
            &run.run.policy.context.model,
            &run.run.policy.provider,
            scrub,
        )?)
    } else if let Some(recovered) = run.recovered_turn {
        Some(recovered.restore(run.run, recovered.workspace.clone(), scrub)?)
    } else {
        None
    };
    // What a dead run of this turn already did, so this run does not do it again.
    let finished = scrub
        .text(&finished_note(&run.run.finished_calls))
        .into_owned();
    let memory = if let Some(saved) = &mut state {
        opening = std::mem::take(&mut saved.messages);
        // An answer resumes at the asking call: its result is the next message.
        if run.run.event.question_answer().is_none() {
            let moved = run.recovered_durable_task.and_then(|r| r.moved_head.as_deref()).map_or_else(
                String::new,
                |c| format!(" The pull request head moved to commit {c}; this run starts on a fresh checkout of that commit and your unpublished edits were not carried."),
            );
            opening.push(Message::User(format!(
                "Resume the accepted objective from this authenticated history. Reconcile native inputs and confirmed effects before taking another action.{moved}{finished}"
            )));
        }
        Loaded::recover(run.memory, std::mem::take(&mut saved.memory), scrub)?
    } else {
        // An answer whose asking call replayed resumes at that call's result,
        // as a restored run does: the result is the decision, and a person's
        // message after it would read as the newest request.
        let resumed_at_call = run.run.event.question_answer().is_some()
            && matches!(opening.last(), Some(Message::ToolResult { .. }));
        if !resumed_at_call {
            let images = super::message_images::current(run.run, image_input)?;
            opening.push(Message::user_with_images(
                format!("{}{finished}", scrub.text(message)),
                images,
            ));
        } else if !finished.is_empty() {
            opening.push(Message::User(finished.trim_start().to_owned()));
        }
        Loaded::new(run.memory)
    };
    Ok(RootSetup {
        opening,
        state,
        memory,
    })
}

/// Each call an earlier run of the turn finished, one line apiece: its tool,
/// what it was called with and what it answered. Empty when there were none.
pub(super) fn finished_note(calls: &[EarlierCall<'_>]) -> String {
    use std::fmt::Write as _;
    if calls.is_empty() {
        return String::new();
    }
    let mut out = String::from(
        "\n\nAn earlier run of this turn died after finishing these calls; their effects stand, so do not repeat them:",
    );
    for call in calls {
        let args = serde_json::Value::Object(call.arguments.clone());
        let _written = write!(out, "\n- {} {args} -> {}", call.tool, call.output).is_ok();
    }
    out
}

impl<'run> Harness<'_, 'run> {
    pub(super) async fn capture_durable_task_root(
        &self,
        task: DurableTaskContext<'static>,
        pause: Option<&Pause>,
    ) -> Result<DurableTaskRecovery> {
        let pause = pause
            .ok_or_else(|| recovery_invalid("child cleanup did not grant a terminal boundary"))?;
        let root = self.root_snapshot(&self.driver, pause).await?;
        DurableTaskRecovery::capture(
            task,
            self.shared.model,
            &self.shared.payload.policy.provider,
            root,
        )
    }

    /// The root as a checkpoint saves it: its transcript, and its loop's
    /// progress with the run's children written in under `pause`.
    async fn root_snapshot(&self, driver: &DriveState, pause: &Pause) -> Result<RootRecovery> {
        let mut driver = driver.clone();
        if !self.shared.registry.save(pause, &mut driver) {
            return Err(recovery_invalid(
                "the child capture permit belongs to another run",
            ));
        }
        let root = RootRecovery {
            messages: self.transcript.messages().to_vec(),
            driver,
            memory: self.shared.run.memory.snapshot().await?,
            pinned: self.context.pinned,
            folds: self.folded_inputs.clone(),
            task_source: self.shared.run.task_source.lock().await.clone(),
        };
        // Checked as a restore will check it, so a checkpoint whose children
        // could not come back is skipped rather than saved.
        root.check()?;
        Ok(root)
    }

    /// A boundary's save, its time told to the sink as save time.
    pub(super) async fn save_boundary(&mut self, driver: &DriveState) -> Option<Ending> {
        let started = std::time::Instant::now();
        let ending = self.boundary_save(driver).await;
        self.spent(started);
        ending
    }

    /// Tells the run's capture owner how long the run waited on a save.
    pub(super) fn spent(&self, started: std::time::Instant) {
        if let Some(sink) = self.shared.recovery {
            sink.spent(started.elapsed());
        }
    }

    async fn boundary_save(&mut self, driver: &DriveState) -> Option<Ending> {
        let (sink, workspace) = self.boundary(driver)?;
        match self.save_owner() {
            Owner::Free => {}
            Owner::Publishing => {
                skipped(RecoverySkip::BusyPublication);
                return None;
            }
            Owner::Ended(ending) => return Some(ending),
        }
        let Some(pause) = self.shared.registry.pause().await else {
            skipped(RecoverySkip::BusyChildren);
            return None;
        };
        // An ordinary turn's boundary save is optional; a task's keeps retrying.
        self.save_under(sink, workspace, driver, &pause, self.task.is_none())
            .await
    }

    pub(super) async fn save_waiting(&mut self, pause: Option<&Pause>) {
        let started = std::time::Instant::now();
        let driver = self.driver.clone();
        if let Some((sink, workspace)) = self.boundary(&driver) {
            if let Some(pause) = pause {
                let _ending = self
                    .save_under(sink, workspace, &driver, pause, false)
                    .await;
            } else {
                skipped(RecoverySkip::BusyChildren);
            }
            self.spent(started);
        }
    }

    /// Where a root's checkpoint goes and the workspace it records, when this
    /// loop takes one at all.
    fn boundary(
        &self,
        driver: &DriveState,
    ) -> Option<(&'run dyn crate::RecoveryBoundarySink, Option<TurnWorkspace>)> {
        if self.depth != 0 || driver.completed_steps() == 0 || self.unconfigured {
            return None;
        }
        let sink = self.shared.recovery?;
        if self.task.is_some() {
            return Some((sink, None));
        }
        // Only a dead run's replacement reads an ordinary turn's save.
        if !self.shared.payload.resume_from_checkpoint {
            return None;
        }
        match sink.workspace() {
            // A workspace no call could have changed is the one a
            // replacement would build again; there is nothing to save.
            Ok(TurnWorkspace::Files { .. })
                if !self
                    .shared
                    .touched
                    .load(std::sync::atomic::Ordering::Relaxed) =>
            {
                None
            }
            Ok(workspace) => Some((sink, Some(workspace))),
            Err(reason) => {
                skipped(reason);
                None
            }
        }
    }

    async fn save_under(
        &mut self,
        sink: &dyn crate::RecoveryBoundarySink,
        workspace: Option<TurnWorkspace>,
        driver: &DriveState,
        pause: &Pause,
        optional: bool,
    ) -> Option<Ending> {
        if !self.shared.run.sessions.is_quiescent() {
            skipped(RecoverySkip::BusySessions);
            return None;
        }
        let file_permit = match sink.try_reserve(self.task.is_some()) {
            Ok(file_permit) => file_permit,
            Err(reason) => {
                skipped(reason);
                return None;
            }
        };
        let snapshot = match self.snapshot_state(driver, pause, workspace).await {
            Ok(state) => RecoverySnapshot {
                run_id: self.shared.run_id.to_owned(),
                turn_id: self.shared.payload.event.turn_id.to_string(),
                fencing_token: self.shared.fencing_token,
                state,
                file_permit,
                optional,
            },
            Err(failure) => {
                tracing::debug!(event = "run_checkpoint_skipped", reason = ?RecoverySkip::Limit, error_code = %failure.code());
                return None;
            }
        };
        let expected = snapshot.witness();
        self.accept(sink.save(snapshot).await, expected)
    }

    async fn snapshot_state(
        &self,
        driver: &DriveState,
        pause: &Pause,
        workspace: Option<TurnWorkspace>,
    ) -> Result<RecoveryState> {
        let root = self.root_snapshot(driver, pause).await?;
        if let Some(mut task) = self
            .task
            .as_ref()
            .and_then(|task| task.inputs.current_durable_task.clone())
        {
            task.covered_input_sequence = self.incorporated_input_sequence;
            task.confirmed_effect_watermark = self.confirmed_effect_watermark;
            return DurableTaskRecovery::capture(
                task,
                self.shared.model,
                &self.shared.payload.policy.provider,
                root,
            )
            .map(RecoveryState::DurableTask);
        }
        let workspace =
            workspace.ok_or_else(|| recovery_invalid("ordinary workspace is not ready"))?;
        TurnSnapshot::capture(
            self.shared.payload,
            workspace,
            self.turn_checkpoint.clone(),
            root,
        )
        .map(RecoveryState::Turn)
    }
}

pub(super) fn restored(run: &AgentRun<'_>) {
    let found = run
        .recovered_turn
        .map(|r| {
            (
                r.descriptor.checkpoint_id.0.as_str(),
                r.descriptor.generation,
            )
        })
        .or_else(|| {
            let r = run.recovered_durable_task?;
            Some((
                r.task.checkpoint_id.as_deref()?,
                r.task.checkpoint_generation?,
            ))
        });
    if let Some((checkpoint_id, generation)) = found {
        tracing::debug!(
            event = "respawn_checkpoint_restored",
            run_id = run.run.run_id.as_ref(),
            turn_id = run.run.event.turn_id.as_ref(),
            fencing_token = run.run.fencing_token,
            checkpoint_id,
            generation
        );
    }
}

/// Continuing plain roots use the same ordered boundary hook as task roots.
pub(super) struct Root;

impl<'s, 'run> guffbolt::Extension<Harness<'s, 'run>> for Root {
    async fn before_model(
        &mut self,
        root: &mut Harness<'s, 'run>,
        _number: u64,
        state: &DriveState,
    ) -> Option<Ending> {
        root.save_boundary(state).await
    }
}

pub(super) fn skipped(reason: RecoverySkip) {
    tracing::debug!(event = "run_checkpoint_skipped", reason = ?reason);
}
