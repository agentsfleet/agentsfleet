//! Where every runner measurement is recorded: one trait, one process-wide
//! slot, and free functions a producer calls.
//!
//! # Why a trait object in a slot
//!
//! The producers live in three crates and none of them should know whether
//! telemetry is on. They call [`turn`] and the rest; each reaches
//! the [`Recorder`] `run` installed, or nothing. That is the daemon's shape
//! (`af_observability::producers`) with one change: the slot holds a trait
//! object rather than a struct of handles, so a test can route one future's
//! measurements to a recorder of its own (`testing::scoped`) without a
//! process-wide install racing every other test in the binary — the way
//! `tracing` routes events with a scoped dispatcher.
//!
//! # Nothing installed is not an error
//!
//! A runner with no endpoint never installs a recorder, and every function
//! here is then a load of an empty slot and a return.

use std::sync::{Arc, OnceLock};
use std::time::Duration;

use af_observability::metrics::label::http::{DiscardReason, Signal};

use af_providers::observe::Observer;
use af_providers::observe::labels::Provider;

use crate::labels::{
    BackgroundProcessExitKind, CacheTrimReason, CheckpointBundleTier, FrameDrop, PushFailure,
    SandboxBuild, SandboxPark, SandboxRelease, SandboxStart, SandboxWait, Tool, ToolOutcome,
    TurnOutcome,
};

/// What every runner measurement is recorded through.
///
/// One method per family, each taking only its closed label set, so a call
/// site cannot attribute a measurement to a label the census never declared.
/// The provider's own measurements are the [`Observer`] it extends: the
/// harness declares them (`af_providers::observe`), and this crate records
/// them with the rest.
pub trait Recorder: Observer {
    /// A run chose its inline memory or a separate load request.
    fn memory_source(&self, source: crate::labels::MemorySource);
    /// One model turn ended, after `elapsed`.
    fn turn(&self, provider: Provider, outcome: TurnOutcome, elapsed: Duration);
    /// A sandbox start ended, after `elapsed`.
    fn sandbox_start(&self, outcome: SandboxStart, elapsed: Duration);
    /// A sandbox tool call's wait for its run's build ended, after `elapsed`.
    fn sandbox_wait(&self, outcome: SandboxWait, elapsed: Duration);
    /// A sandbox's disk release after its report ended, after `elapsed`.
    fn sandbox_release(&self, outcome: SandboxRelease, elapsed: Duration);
    /// `frames` live-tail frames never left the runner.
    fn frames_dropped(&self, reason: FrameDrop, frames: u64);
    /// A memory push did not land.
    fn push_failed(&self, reason: PushFailure);
    /// One tool call ended, after `elapsed`.
    fn tool_call(&self, tool: Tool, outcome: ToolOutcome, elapsed: Duration);
    /// The kernel killed a tenant process for memory.
    fn out_of_memory(&self);
    /// A run's tenant processes had forks refused at the process cap.
    fn pids_limit_hit(&self);
    /// A sandbox kept between a fleet's runs was parked, reused or released.
    fn sandbox_park(&self, outcome: SandboxPark);
    /// A run's sandbox build ended.
    fn sandbox_build(&self, outcome: SandboxBuild);
    /// The span budget shed `spans`.
    fn spans_suppressed(&self, spans: u64);
    /// The export lost `count` entries of `signal` before the collector took
    /// them.
    fn export_discarded(&self, signal: Signal, reason: DiscardReason, count: u64);
    /// An auto-backgrounded process finished, was killed, or stopped on migration.
    fn background_process(&self, daemon: bool, exit_kind: BackgroundProcessExitKind);
    /// A packed checkpoint bundle committed with `files` small files in `tier`.
    fn checkpoint_bundle(&self, tier: CheckpointBundleTier, files: u32);
    /// Deterministic build-cache trimming dropped `entries` for `reason`.
    fn checkpoint_cache_trimmed(&self, reason: CacheTrimReason, entries: u64);
}

/// The recorder `run` installed, once per process.
static INSTALLED: OnceLock<Arc<dyn Recorder>> = OnceLock::new();

/// Installs `recorder` for the rest of the process.
///
/// Answers whether it took: the first install wins, because one process
/// exports through one pipeline and a second would be a second set of series
/// under the same names. It takes in both slots or neither: the provider's
/// slot is claimed first, so an observer already there leaves this one
/// uninstalled rather than recording everything but the provider's
/// measurements.
pub fn install(recorder: Arc<dyn Recorder>) -> bool {
    let observer: Arc<dyn Observer> = Arc::<dyn Recorder>::clone(&recorder);
    af_providers::observe::install(observer) && INSTALLED.set(recorder).is_ok()
}

/// Runs `record` against the recorder in force here, if there is one.
fn with(record: impl FnOnce(&dyn Recorder)) {
    #[cfg(feature = "test-util")]
    if let Some(scoped) = crate::testing::scoped_recorder() {
        record(scoped.as_ref());
        return;
    }
    if let Some(recorder) = INSTALLED.get() {
        record(recorder.as_ref());
    }
}

/// Records one model turn.
pub fn turn(provider: Provider, outcome: TurnOutcome, elapsed: Duration) {
    with(|recorder| recorder.turn(provider, outcome, elapsed));
}

/// Records a sandbox start.
pub fn sandbox_start(outcome: SandboxStart, elapsed: Duration) {
    with(|recorder| recorder.sandbox_start(outcome, elapsed));
}

/// Records a sandbox tool call's wait for its run's build.
pub fn sandbox_wait(outcome: SandboxWait, elapsed: Duration) {
    with(|recorder| recorder.sandbox_wait(outcome, elapsed));
}

/// Records a sandbox's disk release after its report.
pub fn sandbox_release(outcome: SandboxRelease, elapsed: Duration) {
    with(|recorder| recorder.sandbox_release(outcome, elapsed));
}

/// Records live-tail frames lost on the runner.
pub fn frames_dropped(reason: FrameDrop, frames: u64) {
    with(|recorder| recorder.frames_dropped(reason, frames));
}

/// Records a memory push that did not land.
pub fn push_failed(reason: PushFailure) {
    with(|recorder| recorder.push_failed(reason));
}

/// Records one tool call.
pub fn tool_call(tool: Tool, outcome: ToolOutcome, elapsed: Duration) {
    with(|recorder| recorder.tool_call(tool, outcome, elapsed));
}

/// Records a tenant process the kernel killed for memory.
pub fn out_of_memory() {
    with(|recorder| recorder.out_of_memory());
}

/// A run's tenant processes had forks refused at the sandbox's process cap.
pub fn pids_limit_hit() {
    with(|recorder| recorder.pids_limit_hit());
}

/// Records what became of a sandbox parked between a fleet's runs.
pub fn sandbox_park(outcome: SandboxPark) {
    with(|recorder| recorder.sandbox_park(outcome));
}

/// Records how a run's sandbox build ended.
pub fn sandbox_build(outcome: SandboxBuild) {
    with(|recorder| recorder.sandbox_build(outcome));
}

/// Records spans the budget shed.
pub fn spans_suppressed(spans: u64) {
    with(|recorder| recorder.spans_suppressed(spans));
}

/// Records telemetry the export lost before the collector took it.
///
/// Reached through [`route_export_losses`]: the counting wrappers that see a
/// failed export are `af_observability`'s, shared with the daemon.
pub fn export_discarded(signal: Signal, reason: DiscardReason, count: u64) {
    with(|recorder| recorder.export_discarded(signal, reason, count));
}

/// Sends the shared counting wrappers' losses to [`export_discarded`], for a
/// process with no daemon producer set installed.
///
/// Answers whether it took; every caller routes to the same function, so a
/// second call changes nothing.
pub fn route_export_losses() -> bool {
    af_observability::producers::http::route_export_discarded(export_discarded)
}

#[cfg(all(test, feature = "test-util"))]
mod tests {
    use std::time::Duration;

    use af_observability::metrics::label::http::{DiscardReason, Signal};

    use af_providers::observe::labels::{
        DecisionOutcome, DecisionProvider, DecisionPurpose, Provider, RetryReason,
    };

    use crate::labels::{
        FrameDrop, PushFailure, SandboxPark, SandboxStart, Tool, ToolOutcome, TurnOutcome,
    };
    use crate::testing::{Recorded, Tally, scoped};

    /// A scoped future's measurements reach its own recorder, each through
    /// the free function its producer calls, the provider's port included;
    /// outside the scope they do not.
    #[tokio::test]
    async fn a_scoped_future_records_into_its_own_recorder() {
        let (tally, received) = Tally::new();
        let elapsed = Duration::from_millis(3);
        let anthropic = Provider::of("anthropic");
        let tool = Tool::of("file_read");

        scoped(tally, async {
            super::turn(anthropic, TurnOutcome::Completed, elapsed);
            af_providers::observe::retry(anthropic, RetryReason::Transport);
            af_providers::observe::decision(
                DecisionProvider::Openai,
                DecisionPurpose::Goal,
                DecisionOutcome::Timeout,
                elapsed,
            );
            super::sandbox_start(SandboxStart::Failed, elapsed);
            super::frames_dropped(FrameDrop::PostFailed, 4);
            super::push_failed(PushFailure::Refused);
            super::tool_call(tool, ToolOutcome::Interrupted, elapsed);
            super::out_of_memory();
            super::pids_limit_hit();
            super::sandbox_park(SandboxPark::ThawFailed);
            super::spans_suppressed(2);
            super::export_discarded(Signal::Traces, DiscardReason::ExportRejected, 5);
        })
        .await;
        super::push_failed(PushFailure::Internal);

        let recorded: Vec<Recorded> = received.try_iter().collect();
        assert_eq!(
            recorded,
            vec![
                Recorded::Turn(anthropic, TurnOutcome::Completed, elapsed),
                Recorded::Retry(anthropic, RetryReason::Transport),
                Recorded::Decision(
                    DecisionProvider::Openai,
                    DecisionPurpose::Goal,
                    DecisionOutcome::Timeout,
                    elapsed,
                ),
                Recorded::SandboxStart(SandboxStart::Failed, elapsed),
                Recorded::FramesDropped(FrameDrop::PostFailed, 4),
                Recorded::PushFailed(PushFailure::Refused),
                Recorded::ToolCall(tool, ToolOutcome::Interrupted, elapsed),
                Recorded::OutOfMemory,
                Recorded::PidsLimitHit,
                Recorded::SandboxPark(SandboxPark::ThawFailed),
                Recorded::SpansSuppressed(2),
                Recorded::ExportDiscarded(Signal::Traces, DiscardReason::ExportRejected, 5),
            ],
            "everything inside the scope, and the push after it went elsewhere"
        );
    }

    /// A loss the shared counting wrappers report reaches this crate's
    /// recorder once the route is set, and every route call agrees.
    #[tokio::test]
    async fn a_shared_wrappers_loss_reaches_the_runner_recorder() {
        let _first = super::route_export_losses();
        assert!(
            !super::route_export_losses(),
            "the route is set once; a second call changes nothing"
        );
        let (tally, received) = Tally::new();

        scoped(tally, async {
            af_observability::producers::http::export_discarded(
                Signal::Metrics,
                DiscardReason::ExportUncertain,
                3,
            );
        })
        .await;

        assert_eq!(
            received.try_iter().collect::<Vec<_>>(),
            vec![Recorded::ExportDiscarded(
                Signal::Metrics,
                DiscardReason::ExportUncertain,
                3
            )]
        );
    }
}

/// Records the memory path once, before any fallback request can fail or cancel.
pub fn memory_source(source: crate::labels::MemorySource) {
    with(|recorder| recorder.memory_source(source));
}

/// Records one auto-backgrounded process termination by `daemon` and closed `exit_kind`.
pub fn background_process(daemon: bool, exit_kind: BackgroundProcessExitKind) {
    with(|recorder| recorder.background_process(daemon, exit_kind));
}

/// Records one committed packed checkpoint bundle and its packed file count.
pub fn checkpoint_bundle(tier: CheckpointBundleTier, files: u32) {
    with(|recorder| recorder.checkpoint_bundle(tier, files));
}

/// Records build-cache entries trimmed deterministically to enforce a cap.
pub fn checkpoint_cache_trimmed(reason: CacheTrimReason, entries: u64) {
    with(|recorder| recorder.checkpoint_cache_trimmed(reason, entries));
}
