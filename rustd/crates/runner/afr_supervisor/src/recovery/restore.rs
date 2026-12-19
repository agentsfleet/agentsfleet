//! Verify complete base and overlay roots, then land the tree through the
//! sandbox's engine, before the task's history is trusted.

use super::source::{Custody as _, Landing, TaskReading, land_measured};
use super::{Object, Session, transfer::Transfers};
use crate::{Result, client::ControlPlane, error};
use af_core::id::Uuid7;
use af_crypto::secret::SecretBytes;
use af_wire::activity::{
    DurableTaskActivityOperation as Operation, DurableTaskActivityPhase as Phase,
};
use af_wire::durable_task::{
    CHECKPOINT_FORMAT, CheckpointAuthorizationInput, CheckpointMode, CheckpointPlan,
    CheckpointTransferPurpose, DecisionDurableTaskVersion, DurableTaskContext,
};
use zeroize::Zeroizing;

#[derive(Debug)]
pub(crate) struct Restore<'a> {
    pub(crate) plane: &'a ControlPlane,
    pub(crate) transfers: &'a Transfers,
    pub(crate) run: &'a Uuid7,
    pub(crate) workspace: &'a Uuid7,
    pub(crate) fence: u64,
    pub(crate) task: &'a DurableTaskContext<'a>,
    pub(crate) stop: &'a tokio_util::sync::CancellationToken,
}

#[derive(Debug)]
pub(crate) struct Restored {
    pub(crate) plan: CheckpointPlan,
    pub(crate) history: SecretBytes,
    pub(crate) base_paths: Vec<String>,
    #[cfg_attr(not(test), expect(dead_code, reason = "inspected in restore tests"))]
    pub(crate) cache_trimmed: bool,
}

/// How a checkpoint restore lands its saved state.
enum Mode<'a> {
    /// Restore both workspace files and conversation history into the sandbox.
    Workspace(Landing<'a>),
    /// API-only task: verify the checkpoint has no files and restore history only.
    ApiOnly,
    /// Moved pull-request head: skip saved workspace files and restore history only.
    HistoryOnly,
}

impl Restore<'_> {
    /// Restores into `landing`'s sandbox, or with none a checkpoint that
    /// holds no file, and only then reports the restore done: a restore whose
    /// landing fails is reported failed.
    pub(crate) async fn run(&self, landing: Option<Landing<'_>>) -> Result<Restored> {
        self.run_mode(landing.map_or(Mode::ApiOnly, Mode::Workspace))
            .await
    }

    /// Restores only the authenticated conversation history from the task's
    /// checkpoint, skipping saved workspace files after the pull-request head moved.
    pub(crate) async fn run_history_only(&self) -> Result<Restored> {
        self.run_mode(Mode::HistoryOnly).await
    }

    async fn run_mode(&self, mode: Mode<'_>) -> Result<Restored> {
        let activity = af_crypto::entropy::Entropy::new()
            .uuid7(af_core::clock::now())?
            .to_string();
        super::activity::emit(
            self.plane,
            self.run,
            &self.task.durable_task_id,
            &activity,
            Operation::Restore,
            Phase::Preparing,
            None,
        )
        .await;
        let mut progress = super::progress::Progress::default();
        let restored = self.restore(&activity, &mut progress, mode).await;
        let phase = if restored.is_ok() {
            Phase::Restored
        } else {
            Phase::Failed
        };
        super::activity::emit(
            self.plane,
            self.run,
            &self.task.durable_task_id,
            &activity,
            Operation::Restore,
            phase,
            Some(&progress),
        )
        .await;
        restored
    }

    fn checked_plan(
        &self,
        checkpoint: &Uuid7,
        response: af_wire::durable_task::CheckpointAuthorizations,
    ) -> Result<CheckpointPlan> {
        let unexpected = !response.objects.is_empty();
        // Wrapped so each unexpected object's data key is wiped as it drops.
        response
            .objects
            .into_iter()
            .map(Object::from)
            .for_each(drop);
        let plan = response.plan;
        // The toolbox the checkpoint was taken on is recorded, never
        // compared: a task's files restore on whatever build runs it next.
        if unexpected
            || plan.checkpoint_id != checkpoint.as_str()
            || plan.format_version != CHECKPOINT_FORMAT
            || plan.mode != CheckpointMode::Incremental
            || plan.covered_input_sequence > self.task.covered_input_sequence
            || plan.effect_watermark > self.task.confirmed_effect_watermark
        {
            return Err(error::config(
                "checkpoint bootstrap is incompatible with current task",
            ));
        }
        Ok(plan)
    }

    /// Authorizes the task's checkpoint, which mints its reader pin, restores
    /// it, and releases the pin whether or not the restore landed.
    async fn restore(
        &self,
        activity: &str,
        progress: &mut super::progress::Progress,
        mode: Mode<'_>,
    ) -> Result<Restored> {
        let started = tokio::time::Instant::now();
        let checkpoint = Uuid7::parse(
            self.task
                .checkpoint_id
                .as_deref()
                .ok_or_else(|| error::config("task has no recovery checkpoint"))?,
        )?;
        let task = DecisionDurableTaskVersion {
            durable_task_id: self.task.durable_task_id.to_string(),
            generation: self.task.generation,
        };
        let plan = self.authorized_plan(&checkpoint, &task).await?;
        let pin = plan.pin.id.clone();
        let restored = self
            .restore_authorized(
                activity,
                progress,
                mode,
                (started, checkpoint.clone(), task),
                plan,
            )
            .await;
        self.release(&checkpoint, &pin).await;
        restored
    }

    /// Releases the reader pin `pin` on `checkpoint`. A release that fails
    /// is logged and left to the pin's expiry: the restore's own outcome
    /// stands either way.
    pub(super) async fn release(&self, checkpoint: &Uuid7, pin: &str) {
        let released = match Uuid7::parse(pin) {
            Ok(pin) => {
                self.plane
                    .durable_task_checkpoint_pin_release(self.run, checkpoint, &pin, self.fence)
                    .await
            }
            Err(error) => Err(error.into()),
        };
        if let Err(error) = released {
            let error_code = error.code();
            tracing::warn!(event = "checkpoint_pin_release_failed", %error_code);
        }
    }

    async fn restore_authorized(
        &self,
        activity: &str,
        progress: &mut super::progress::Progress,
        mode: Mode<'_>,
        (started, checkpoint, task): (tokio::time::Instant, Uuid7, DecisionDurableTaskVersion),
        plan: CheckpointPlan,
    ) -> Result<Restored> {
        let authorized = started.elapsed();
        let generation = plan.generation;
        // Read only where files land: a task that ran with no sandbox lands
        // none.
        let taken = plan
            .sandbox
            .as_ref()
            .map(|sandbox| super::taken::environment(&plan.toolbox_digest, sandbox))
            .ok_or_else(|| error::config("checkpoint was taken in no sandbox"));
        let mut session = Session {
            plane: self.plane,
            run: self.run,
            workspace: self.workspace,
            fence: self.fence,
            task,
            activity_id: activity.to_owned(),
            plan,
            progress,
            transfers: self.transfers.clone(),
            stop: self.stop,
            authorized: super::authorized::Authorized::default(),
        };
        session
            .progress(Operation::Restore, Phase::Verifying, None)
            .await;
        let (history_ids, base_paths, cache_trimmed, fetch_elapsed) = match mode {
            Mode::Workspace(landing) => {
                let reading = TaskReading::new(&mut session);
                let (reading, fetch_elapsed) =
                    land_measured(reading, (checkpoint, generation), taken?, landing).await?;
                (
                    reading.history,
                    reading.base_paths,
                    reading.cache_trimmed,
                    fetch_elapsed,
                )
            }
            Mode::ApiOnly => {
                let mut reading = TaskReading::new(&mut session);
                if !reading.tree().await?.entries().is_empty() {
                    return Err(error::config("checkpoint files require a workspace"));
                }
                (
                    reading.history,
                    reading.base_paths,
                    reading.cache_trimmed,
                    std::time::Duration::ZERO,
                )
            }
            Mode::HistoryOnly => {
                let history_ids = session.history_objects().await?;
                (history_ids, Vec::new(), false, std::time::Duration::ZERO)
            }
        };
        let landed = started.elapsed();
        let history = session.history(history_ids).await?;
        log_measured(session.progress, started, authorized, landed, fetch_elapsed);
        Ok(Restored {
            plan: session.plan,
            history,
            base_paths,
            cache_trimmed,
        })
    }

    async fn authorized_plan(
        &self,
        checkpoint: &Uuid7,
        task: &DecisionDurableTaskVersion,
    ) -> Result<CheckpointPlan> {
        let response = self
            .plane
            .durable_task_checkpoint_authorizations(
                self.run,
                checkpoint,
                &CheckpointAuthorizationInput {
                    fencing_token: self.fence,
                    durable_task: task.clone(),
                    purpose: CheckpointTransferPurpose::Restore,
                    pin_id: None,
                    object_ids: Vec::new(),
                },
            )
            .await?;
        let pin_id = response.plan.pin.id.clone();
        match self.checked_plan(checkpoint, response) {
            Ok(plan) => Ok(plan),
            Err(failure) => {
                self.release(checkpoint, &pin_id).await;
                Err(failure)
            }
        }
    }
}

impl Session<'_> {
    async fn history(&mut self, ids: Vec<String>) -> Result<SecretBytes> {
        const MAX_HISTORY_BYTES: usize = 64 * 1024 * 1024;
        self.authorized.expect(ids.clone());
        let mut history = Zeroizing::new(Vec::new());
        let mut digests = Vec::new();
        for batch in ids.chunks(af_chunk_store::READ_WINDOW) {
            let chunks = self.download_batch(batch).await?;
            for (id, bytes) in batch.iter().zip(chunks) {
                if history.len().saturating_add(bytes.expose().len()) > MAX_HISTORY_BYTES {
                    return Err(error::config("checkpoint history byte bound exceeded"));
                }
                digests.push((
                    id.clone(),
                    af_core::etag::sha256_hex(bytes.expose()),
                    crate::byte_count(bytes.expose().len()),
                ));
                history.extend_from_slice(bytes.expose());
            }
        }
        let root = af_crypto::checkpoint_digest::history_root(
            digests
                .iter()
                .map(|(id, digest, size)| (id.as_str(), digest.as_str(), *size)),
        );
        if self.plan.history_digest.as_deref() != Some(root.as_str()) {
            return Err(error::config("checkpoint history root mismatch"));
        }
        Ok(SecretBytes::new(std::mem::take(&mut *history)))
    }
}

#[cfg(test)]
#[path = "tests/restore/nonempty.rs"]
mod nonempty_tests;

/// Where a restore's time goes, so its cost is measured before it is
/// tuned: authorization, fetching vs importing files, then history.
fn log_measured(
    progress: &super::progress::Progress,
    started: tokio::time::Instant,
    authorized: std::time::Duration,
    landed: std::time::Duration,
    fetch_elapsed: std::time::Duration,
) {
    let files_elapsed = landed.saturating_sub(authorized);
    let import_elapsed = files_elapsed.saturating_sub(fetch_elapsed);
    let authorize_ms = millis(authorized);
    let files_ms = millis(files_elapsed);
    let fetch_ms = millis(fetch_elapsed);
    let import_ms = millis(import_elapsed);
    let history_ms = millis(started.elapsed().saturating_sub(landed));
    let total_ms = millis(started.elapsed());
    tracing::info!(
        event = "checkpoint_restore_measured",
        objects = progress.completed,
        acknowledged_bytes = progress.bytes.acknowledged,
        authorize_ms,
        files_ms,
        fetch_ms,
        import_ms,
        history_ms,
        total_ms,
    );
}

fn millis(elapsed: std::time::Duration) -> u64 {
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}
