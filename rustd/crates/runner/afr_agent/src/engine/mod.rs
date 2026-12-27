//! The seam between the supervisor and whatever runs a turn.

mod boundary;
pub use boundary::{
    CommittedRecovery, FileRecoveryPermit, Publication, Published, RecoveryBoundarySink,
    RecoveryReceipt, RecoverySave, RecoverySkip, RecoverySnapshot, RecoveryState,
};
mod meter;
pub(crate) use boundary::RecoveryWitness;
pub use meter::Meter;
mod recovery;
mod root_recovery;
pub(crate) use af_wire::run::FoldRef;
pub(crate) use root_recovery::{RootRecovery, StoppedDaemon};
mod turn_recovery;
pub use turn_recovery::{TurnRecovery, TurnSnapshot};
#[cfg(test)]
mod boundary_tests;
#[cfg(test)]
pub(crate) mod recovery_tests;
#[cfg(test)]
mod turn_recovery_chain_tests;
#[cfg(test)]
mod turn_recovery_tests;
pub use recovery::DurableTaskRecovery;

use std::fmt;

use crate::ExecutionResult;
use af_egress::Mint;
use af_wire::activity::ActivityFrame;
use af_wire::memory::MemoryDelta;
use af_wire::policy::ExecutionPolicy;
use af_wire::run::RunPayload;
use af_wire::tool_detail::ToolCallRecord;
use af_wire::tool_trace::ToolTrace;
use afr_guest_client::AgentSource;
use afr_memory::Seed;
use afr_tools::RunVerbs;
use tokio_util::sync::CancellationToken;

use crate::error::Result;

/// Where a run's activity frames go.
///
/// Emitting never blocks the run: the supervisor's sender drops and counts
/// what the daemon cannot take. Any `Fn(ActivityFrame)` is a sink, so a test
/// passes a closure where production passes the activity sender.
pub trait EventSink: Send + Sync {
    /// Hands one frame to the live tail.
    fn emit(&self, frame: ActivityFrame<'static>);
}

impl<F> EventSink for F
where
    F: Fn(ActivityFrame<'static>) + Send + Sync,
{
    fn emit(&self, frame: ActivityFrame<'static>) {
        self(frame);
    }
}

/// One message a person sent the fleet while the run works, assigned to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folded {
    /// Stable turn identity retained for exact checkpoint publication and adoption.
    pub turn_id: String,
    /// Its place in the fleet's order; the report names the last one read.
    pub sequence: i64,
    /// What the person wrote, unscrubbed: the run masks it with everything else.
    pub text: String,
}

/// Where a run's root takes the messages a person sends while it works.
///
/// The loop asks for an assignment before each model call. An assignment never
/// fails the run: an implementation logs what went wrong and answers nothing,
/// and the next assignment asks again from the same place, so a lost answer
/// loses no message.
#[async_trait::async_trait]
pub trait Inbox: Send + Sync + fmt::Debug {
    /// The messages sent after `after_sequence`, oldest first.
    /// An implementation driven by push wakeups may skip the daemon round trip
    /// when no wakeup arrived since the previous check.
    async fn assign(&self, after_sequence: i64) -> Vec<Folded>;

    /// The authoritative post-answer check before the loop completes.
    /// Implementations that elide intermediate checks must still query the
    /// daemon here so no message admitted while the answer streamed is missed.
    async fn assign_final(&self, after_sequence: i64) -> Vec<Folded> {
        self.assign(after_sequence).await
    }

    /// Waits cancel-safely for a push wakeup signalling that new inbox input
    /// arrived for this run. Implementations without push wakeups stay pending.
    async fn wait_ready(&self) {
        std::future::pending::<()>().await;
    }
}

/// Writes a run's memory back while it runs, fenced like the push before the
/// report.
///
/// Best effort, as that push is: the final push carries every entry again and
/// is the one the report waits for, so a checkpoint that fails is logged by
/// its implementation and the run goes on.
#[async_trait::async_trait]
pub trait Checkpoint: Send + Sync + fmt::Debug {
    /// Writes `memory` back.
    ///
    /// # Errors
    /// [`Error::checkpoint`](crate::Error::checkpoint): the write failed. The
    /// run goes on; the push before the report carries every entry again.
    async fn push(&self, memory: Vec<MemoryDelta<'static>>) -> Result<()>;
}

/// How a turn's uploaded file fared during runner fetch, digest check, and sandbox placement.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UploadPlacement {
    /// Verified bytes were placed (or already existed at matching size) in the sandbox.
    Placed,
    /// Fetch, digest verification, or sandbox write failed; carries a bounded safe reason.
    Unplaced {
        /// Safe reason rendered in the model-visible not-placed line.
        reason: String,
    },
}

/// One upload prepared by the supervisor for an agent run (current or history turn).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedUpload {
    /// Upload identifier matching [`af_wire::run::RunUpload::id`].
    pub id: String,
    /// Placement outcome inside the run's sandbox.
    pub placement: UploadPlacement,
    /// Verified plaintext bytes for a current-turn upload (retained even if sandbox
    /// placement failed so listed media kinds still reach the model). `None` for
    /// history turns or when fetch or digest verification failed.
    pub verified_bytes: Option<bytes::Bytes>,
}

/// Files and patch results prepared for the agent in the run's sandbox.
#[derive(Debug, Default)]
pub struct PreparedWorkspace<'run> {
    /// Supervisor-prepared uploads (placement outcomes and verified current-turn bytes).
    pub uploads: &'run [PreparedUpload],
    /// Per-repository patch outcomes in the same order as the incoming overlays.
    pub overlay_results: &'run [Vec<crate::OverlayOutcome>],
}

/// Everything one run is given.
pub struct AgentRun<'run> {
    /// Optional live capture owner; absence cannot acknowledge a checkpoint.
    pub recovery: Option<&'run dyn RecoveryBoundarySink>,
    /// Authenticated history restored with the same frozen file generation.
    pub recovered_durable_task: Option<&'run DurableTaskRecovery>,
    /// Exact ordinary generation restored and adopted before the agent starts.
    pub recovered_turn: Option<&'run TurnRecovery>,
    /// Native intent and recovery read completed before sandbox construction.
    pub prepared_durable_task: Option<&'run crate::PreparedDurableTask>,
    /// The run being run.
    pub run: &'run RunPayload<'run>,
    /// What the supervisor made available before the first agent request.
    pub workspace: PreparedWorkspace<'run>,
    /// The fleet's memory, loaded before the run started, and where a
    /// recall past it asks.
    pub memory: Seed<'run>,
    /// Where the run's sandbox-side calls get the sandbox's guest agent. The
    /// run's build fills it while the run goes on; a run with no sandbox
    /// passes one that answers `NoSandbox`.
    pub agent: &'run dyn AgentSource,
    /// The browser supported by the run's engine and egress policy.
    pub browser: Option<&'run dyn guffbolt::tools::browser::Browser>,
    /// Mints the credentials the run's policy names, under the held run.
    pub mint: &'run dyn Mint,
    /// The `agentsfleetd` verbs the schedule and message tools reach, fenced
    /// by the held run.
    pub verbs: &'run dyn RunVerbs,
    /// Writes the run's memory back every `memory_checkpoint_every` calls.
    pub checkpoint: &'run dyn Checkpoint,
    /// Where the root takes the messages a person sends while it works.
    pub inbox: &'run dyn Inbox,
    /// Where activity frames go.
    pub events: &'run dyn EventSink,
    /// The tokens the run has spent so far, which the engine adds to after
    /// each turn and the supervisor reads into every renewal.
    pub meter: &'run Meter,
    /// Cancelled when the run ends early. The engine closes every open call
    /// `interrupted` and returns what it has.
    pub stop: &'run CancellationToken,
}

impl fmt::Debug for AgentRun<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AgentRun")
            .field("run_id", &self.run.run_id)
            .field("memory", &self.memory.len())
            .field("agent", &self.agent)
            .finish_non_exhaustive()
    }
}

/// What a finished run hands back to the supervisor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunOutput {
    /// Private history paired with frozen files by the supervisor's recovery owner.
    pub recovery: Option<DurableTaskRecovery>,
    /// Native decision-backed disposition at the last completed safe boundary.
    /// A conversational answer alone never supplies a durable task outcome.
    pub task: Option<af_wire::durable_task::DurableTaskReport>,
    /// The result the report carries.
    pub result: ExecutionResult<'static>,
    /// The memory to push, fenced, before the report.
    pub memory: Vec<MemoryDelta<'static>>,
    /// Known calls and their outcomes, including an empty trace when no tool ran.
    /// None means trace data was unavailable.
    pub trace: Option<ToolTrace<'static>>,
    /// Each finished call's full record, posted before the report.
    pub records: Vec<ToolCallRecord<'static>>,
    /// The last folded message a completed model call read, when the run
    /// answered: each message assigned up to it is answered by this result.
    pub folded_through_sequence: Option<i64>,
}

/// What a run needs prepared before its turn runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Needs {
    /// Whether any of its tools runs inside a sandbox. A run whose tools all
    /// run in the supervisor starts none.
    pub sandbox: bool,
}

/// Runs one run's turn.
#[async_trait::async_trait]
pub trait AgentEngine: Send + Sync + fmt::Debug {
    /// Reads a task-bound run's native inputs before any sandbox or checkout
    /// is provisioned; a run bound to no task prepares nothing. Engines
    /// without durable coordination refuse a task-bound run explicitly.
    async fn prepare_durable_task(
        &self,
        run: &RunPayload<'_>,
        _verbs: &dyn RunVerbs,
    ) -> Result<Option<crate::PreparedDurableTask>> {
        if run.durable_task.is_some() {
            return Err(crate::decision::unavailable());
        }
        Ok(None)
    }

    /// Says what a run under `policy` needs, before anything is prepared
    /// for it.
    ///
    /// # Errors
    /// The policy names a tool this engine cannot host. The run is refused
    /// rather than run with a quieter tool set than its author wrote.
    fn admit(&self, policy: &ExecutionPolicy<'_>) -> Result<Needs>;

    /// Runs the turn to its end.
    ///
    /// A failure the fleet caused is a result, not an error: it comes back as
    /// a failed [`ExecutionResult`]. An error here means the engine itself
    /// could not run.
    async fn run(&self, run: AgentRun<'_>) -> Result<RunOutput>;
}

#[cfg(test)]
mod tests;
