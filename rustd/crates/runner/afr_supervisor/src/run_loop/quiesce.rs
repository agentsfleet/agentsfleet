//! The pause a boundary's save holds, and the release that ends its quiesce.
//!
//! ```text
//!   no call in flight ─► freeze tenant ─► walk ─► thaw tenant  the run waits
//!   changes ─► register ─► seal ─► PUT ─► pages ─► commit ─► release   it does not
//! ```
//!
//! A live tenant process no longer skips the save: the pause freezes it
//! (`afr_engine::quiesce_workspace`, through the sandbox's snapshots where
//! its engine offers them). A call still in flight does, before any freeze
//! or quiesce.

use af_chunk_store::Change;
use af_core::id::Uuid7;
use afr_agent::{FileRecoveryPermit, RecoverySkip};
use afr_engine::{FREEZE_TENANT, PausedWork, Quiesced, Quiescence, Sandbox};
use futures_util::{StreamExt as _, TryStreamExt as _, stream::BoxStream};

use crate::{Result, error, recovery::ChangeSource};

/// The stage a file walk quiesces at: the workspace read as files, each changed
/// one copied under the pause.
const STAGE: u8 = 1;

/// How a boundary's pause ended.
pub(crate) enum Quiescing<'a> {
    /// No pause was taken, for this reason.
    Skipped(RecoverySkip),
    /// The workspace, held under a pause that has ended.
    Quiesced(Box<dyn Quiesced + 'a>),
}

/// Proves no call of `sandbox`'s guest agent in flight, then runs
/// `quiesce`, which pauses the workspace, quiesces it and resumes it, the resume
/// running whether or not the quiesce was taken. Nothing here calls the daemon.
///
/// # Errors
/// The engine could not tell whether a tenant process runs.
pub(crate) async fn quiesce_sandbox<'a>(
    sandbox: &dyn Sandbox,
    quiesce: impl Future<Output = afr_engine::Result<Box<dyn Quiesced + 'a>>>,
) -> Result<Quiescing<'a>> {
    match sandbox.agent().calls_idle().await {
        Ok(true) => {}
        Ok(false) => return Ok(Quiescing::Skipped(RecoverySkip::BusyAgent)),
        Err(failure) => {
            tracing::debug!(event = "run_checkpoint_agent_unproved", error_code = %failure.code());
            return Ok(Quiescing::Skipped(RecoverySkip::Unavailable));
        }
    }
    // Read for its refusal alone: a running tenant process is frozen by the
    // pause, or refuses it where nothing can freeze it.
    let _running = sandbox
        .quiesce()
        .await
        .map_err(|source| error::boundary("cannot prove live capture tenant quiescence", source))?;
    let paused = tokio::time::Instant::now();
    match quiesce.await {
        Ok(quiesce) => {
            let engine: &str = sandbox.environment().engine.into();
            let paused_ms = u64::try_from(paused.elapsed().as_millis()).unwrap_or(u64::MAX);
            let PausedWork {
                entries,
                changed_bytes,
            } = quiesce.paused_work();
            tracing::info!(
                event = "checkpoint_paused",
                engine,
                stage = STAGE,
                entries,
                changed_bytes,
                paused_ms
            );
            Ok(Quiescing::Quiesced(quiesce))
        }
        Err(failure) if failure.unsupported_operation() == Some(FREEZE_TENANT) => {
            Ok(Quiescing::Skipped(RecoverySkip::BusyProcesses))
        }
        // A workspace that cannot be read out skips this save, as one the
        // host could not scan did: the run goes on.
        Err(failure) => {
            let error_code = failure.code();
            tracing::warn!(event = "run_checkpoint_export_failed", %error_code);
            Ok(Quiescing::Skipped(RecoverySkip::Unavailable))
        }
    }
}

/// Releases `quiesce`, naming the generation its publication committed, once
/// the daemon answered that commit.
pub(crate) async fn release(quiesce: Box<dyn Quiesced + '_>, committed: Option<&Uuid7>) {
    if let Err(failure) = quiesce.release(committed).await {
        let error_code = failure.code();
        tracing::warn!(event = "checkpoint_quiesce_release_failed", %error_code);
    }
}

/// The guest agent's own file jobs must be idle before a capture reads the
/// workspace.
pub(super) async fn agent_idle(sandbox: &dyn Sandbox) -> Result<bool> {
    sandbox
        .agent()
        .recovery_idle()
        .await
        .map_err(|source| error::boundary("cannot prove guest agent file jobs idle", source))
}

/// A quiesce read as the changes a publication consumes.
pub(crate) struct QuiesceSource<'a>(pub(crate) &'a dyn Quiesced);

impl ChangeSource for QuiesceSource<'_> {
    fn changes(&self) -> BoxStream<'_, Result<Change>> {
        self.0
            .changes()
            .map_err(|source| error::boundary("a quiesce's changes could not be read", source))
            .boxed()
    }

    fn parent(&self) -> Option<&Uuid7> {
        self.0.parent()
    }
}

#[cfg(test)]
#[path = "tests/quiesce_pause.rs"]
mod pause_tests;

impl super::Run<'_> {
    pub(super) async fn reserve_terminal_capture(
        &self,
        sandbox: &dyn Sandbox,
        recoverable: bool,
    ) -> Result<Option<FileRecoveryPermit>> {
        if !recoverable {
            return Ok(None);
        }
        match agent_idle(sandbox).await {
            Ok(true) => self.lessee.recovery.file(&self.interrupt).await.map(Some),
            Ok(false) => Err(error::capture_unavailable(
                "terminal capture has active file work",
            )),
            Err(failure) => {
                let error_code = failure.code();
                tracing::warn!(event = "run_checkpoint_agent_unproved", %error_code);
                Err(failure)
            }
        }
    }
}

/// Refuses a capture or restore while a tenant process remains.
pub(super) async fn prove_quiescent(sandbox: &dyn Sandbox) -> Result<()> {
    match sandbox
        .quiesce()
        .await
        .map_err(|source| error::boundary("cannot prove tenant quiescence", source))?
    {
        Quiescence::Quiet => Ok(()),
        Quiescence::Busy => Err(error::config(
            "a tenant process still owns the recovery workspace",
        )),
    }
}
