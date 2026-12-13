//! A recorder a test reads back, and the scope that routes one future's
//! measurements to it.
//!
//! The scope is thread-local and set around every poll of the future it
//! wraps, so a test on any runtime sees exactly what its own future recorded:
//! the work it spawned elsewhere and every other test in the binary record
//! into whatever is installed, never into this.

use std::cell::RefCell;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};
use std::task::{Context, Poll};
use std::time::Duration;

use af_observability::metrics::label::http::{DiscardReason, Signal};
use af_observability::metrics::label::mcp::McpOutcome;

use af_observability::metrics::label::models::CallOutcome;
use af_providers::observe::Observer;
use af_providers::observe::labels::{
    DecisionOutcome, DecisionProvider, DecisionPurpose, Provider, RetryReason,
};

use crate::labels::{
    BackgroundProcessExitKind, CacheTrimReason, CheckpointBundleTier, FrameDrop, PushFailure,
    SandboxBuild, SandboxPark, SandboxRelease, SandboxStart, SandboxWait, Tool, ToolOutcome,
    TurnOutcome,
};
use crate::record::Recorder;

/// One measurement, as a test reads it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Recorded {
    /// [`Observer::decision`].
    Decision(DecisionProvider, DecisionPurpose, DecisionOutcome, Duration),
    /// [`Recorder::memory_source`].
    MemorySource(crate::labels::MemorySource),
    /// The observed usage of one model request.
    ModelTokens(String, Provider, af_wire::usage::ObservedTokens),
    /// One model request and its safe catalogue identity.
    ModelCall(String, Provider, CallOutcome, Duration, Option<Duration>),
    /// [`Recorder::turn`].
    Turn(Provider, TurnOutcome, Duration),
    /// [`Observer::retry`].
    Retry(Provider, RetryReason),
    /// [`Recorder::sandbox_start`].
    SandboxStart(SandboxStart, Duration),
    /// [`Recorder::sandbox_wait`].
    SandboxWait(SandboxWait, Duration),
    /// [`Recorder::sandbox_release`].
    SandboxRelease(SandboxRelease, Duration),
    /// [`Recorder::frames_dropped`].
    FramesDropped(FrameDrop, u64),
    /// [`Recorder::push_failed`].
    PushFailed(PushFailure),
    /// [`Recorder::tool_call`].
    ToolCall(Tool, ToolOutcome, Duration),
    /// [`Recorder::out_of_memory`].
    OutOfMemory,
    /// [`Recorder::pids_limit_hit`].
    PidsLimitHit,
    /// [`Recorder::sandbox_park`].
    SandboxPark(SandboxPark),
    /// [`Recorder::sandbox_build`].
    SandboxBuild(SandboxBuild),
    /// [`Recorder::spans_suppressed`].
    SpansSuppressed(u64),
    /// [`Recorder::export_discarded`].
    ExportDiscarded(Signal, DiscardReason, u64),
    /// [`Recorder::background_process`].
    BackgroundProcess(bool, BackgroundProcessExitKind),
    /// [`Recorder::checkpoint_bundle`].
    CheckpointBundle(CheckpointBundleTier, u32),
    /// [`Recorder::checkpoint_cache_trimmed`].
    CheckpointCacheTrimmed(CacheTrimReason, u64),
    /// [`Recorder::mcp_connect`].
    McpConnect(McpOutcome, Duration),
    /// [`Recorder::mcp_call`].
    McpCall(McpOutcome, Duration),
}

/// A recorder that hands every measurement to its receiver.
#[derive(Debug)]
pub struct Tally(Sender<Recorded>);

impl Tally {
    /// A recorder, and where what it records arrives.
    #[must_use]
    pub fn new() -> (Arc<Self>, Receiver<Recorded>) {
        let (sent, received) = mpsc::channel();
        (Arc::new(Self(sent)), received)
    }

    fn send(&self, recorded: Recorded) {
        // A test that dropped its receiver asserts nothing about telemetry.
        let _unread = self.0.send(recorded);
    }
}

impl Observer for Tally {
    fn decision(
        &self,
        provider: DecisionProvider,
        purpose: DecisionPurpose,
        outcome: DecisionOutcome,
        elapsed: Duration,
    ) {
        self.send(Recorded::Decision(provider, purpose, outcome, elapsed));
    }

    fn model_tokens(&self, model: &str, provider: Provider, usage: af_wire::usage::ObservedTokens) {
        self.send(Recorded::ModelTokens(model.to_owned(), provider, usage));
    }

    fn model_call(
        &self,
        model: &str,
        provider: Provider,
        outcome: CallOutcome,
        elapsed: Duration,
        first_text: Option<Duration>,
    ) {
        self.send(Recorded::ModelCall(
            model.to_owned(),
            provider,
            outcome,
            elapsed,
            first_text,
        ));
    }

    fn retry(&self, provider: Provider, reason: RetryReason) {
        self.send(Recorded::Retry(provider, reason));
    }
}

impl Recorder for Tally {
    fn memory_source(&self, source: crate::labels::MemorySource) {
        self.send(Recorded::MemorySource(source));
    }

    fn turn(&self, provider: Provider, outcome: TurnOutcome, elapsed: Duration) {
        self.send(Recorded::Turn(provider, outcome, elapsed));
    }

    fn sandbox_start(&self, outcome: SandboxStart, elapsed: Duration) {
        self.send(Recorded::SandboxStart(outcome, elapsed));
    }

    fn sandbox_wait(&self, outcome: SandboxWait, elapsed: Duration) {
        self.send(Recorded::SandboxWait(outcome, elapsed));
    }

    fn sandbox_release(&self, outcome: SandboxRelease, elapsed: Duration) {
        self.send(Recorded::SandboxRelease(outcome, elapsed));
    }

    fn frames_dropped(&self, reason: FrameDrop, frames: u64) {
        self.send(Recorded::FramesDropped(reason, frames));
    }

    fn push_failed(&self, reason: PushFailure) {
        self.send(Recorded::PushFailed(reason));
    }

    fn tool_call(&self, tool: Tool, outcome: ToolOutcome, elapsed: Duration) {
        self.send(Recorded::ToolCall(tool, outcome, elapsed));
    }

    fn out_of_memory(&self) {
        self.send(Recorded::OutOfMemory);
    }

    fn pids_limit_hit(&self) {
        self.send(Recorded::PidsLimitHit);
    }

    fn sandbox_park(&self, outcome: SandboxPark) {
        self.send(Recorded::SandboxPark(outcome));
    }

    fn sandbox_build(&self, outcome: SandboxBuild) {
        self.send(Recorded::SandboxBuild(outcome));
    }

    fn spans_suppressed(&self, spans: u64) {
        self.send(Recorded::SpansSuppressed(spans));
    }

    fn export_discarded(&self, signal: Signal, reason: DiscardReason, count: u64) {
        self.send(Recorded::ExportDiscarded(signal, reason, count));
    }

    fn background_process(&self, daemon: bool, exit_kind: BackgroundProcessExitKind) {
        self.send(Recorded::BackgroundProcess(daemon, exit_kind));
    }

    fn checkpoint_bundle(&self, tier: CheckpointBundleTier, files: u32) {
        self.send(Recorded::CheckpointBundle(tier, files));
    }

    fn checkpoint_cache_trimmed(&self, reason: CacheTrimReason, entries: u64) {
        self.send(Recorded::CheckpointCacheTrimmed(reason, entries));
    }

    fn mcp_connect(&self, outcome: McpOutcome, elapsed: Duration) {
        self.send(Recorded::McpConnect(outcome, elapsed));
    }

    fn mcp_call(&self, outcome: McpOutcome, elapsed: Duration) {
        self.send(Recorded::McpCall(outcome, elapsed));
    }
}

thread_local! {
    /// The recorder the future being polled on this thread routes to.
    static SCOPED: RefCell<Option<Arc<dyn Recorder>>> = const { RefCell::new(None) };
}

/// The recorder the future being polled on this thread routes to, if any.
pub(crate) fn scoped_recorder() -> Option<Arc<dyn Recorder>> {
    SCOPED.with(|slot| slot.borrow().clone())
}

/// `future`, recording into `recorder` whenever it is polled: the runner's
/// own families, and the provider measurements `af_providers` observes.
pub fn scoped<F: Future>(recorder: Arc<dyn Recorder>, future: F) -> Scoped<F> {
    let observer: Arc<dyn Observer> = Arc::<dyn Recorder>::clone(&recorder);
    Scoped {
        recorder,
        inner: Box::pin(af_providers::testing::scoped(observer, future)),
    }
}

/// A future whose measurements go to one recorder. See [`scoped`].
#[derive(Debug)]
pub struct Scoped<F> {
    recorder: Arc<dyn Recorder>,
    inner: Pin<Box<af_providers::testing::Scoped<F>>>,
}

/// Puts the previous scope back when a poll ends, panicking or not.
struct Restore(Option<Arc<dyn Recorder>>);

impl Drop for Restore {
    fn drop(&mut self) {
        let previous = self.0.take();
        SCOPED.with(|slot| *slot.borrow_mut() = previous);
    }
}

impl<F: Future> Future for Scoped<F> {
    type Output = F::Output;

    fn poll(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        let this = self.get_mut();
        let previous = SCOPED.with(|slot| slot.replace(Some(Arc::clone(&this.recorder))));
        let _restore = Restore(previous);
        this.inner.as_mut().poll(cx)
    }
}
