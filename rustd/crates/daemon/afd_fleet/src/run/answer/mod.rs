//! What a poll answers, as the bytes a runner reads.
//!
//! Split from [`super::pull`] because it is the half with no decisions in it:
//! everything here renders a conclusion someone else reached. Keeping it apart
//! is what lets the verb next door read as a sequence of decisions rather than
//! as a sequence of decisions interleaved with serialization.

use af_core::id::Uuid7;
use af_wire::decision::DecisionAssignment;
use af_wire::memory::MemoryLoadResponse;
use af_wire::policy::ExecutionPolicy;
use af_wire::run::{Owner, RunPayload, RunUpload, Turn};
use af_wire::turn::{TurnEnvelope, TurnKind};

use crate::run::envelope::Acquired;
use crate::run::installed::Installed;

/// The event a poll that issued nothing is logged under.
pub(super) const EVENT_NO_WORK: &str = "runner_run_no_work";

/// The event an issued run is logged under.
pub(super) const EVENT_ASSIGNED: &str = "runner_run_issued";

/// The event a refused delivery is logged under.
pub(super) const EVENT_REFUSED: &str = "runner_run_refused";

/// The event a delivery ended after its runs kept lapsing is logged under.
///
/// Its own name rather than [`EVENT_REFUSED`]'s: no gate refused anything, and
/// a count of refusals must not rise with lapsed runs.
pub(super) const EVENT_ABANDONED: &str = "runner_run_abandoned";

/// A placement decision that sends no frame; its reason stays in bounded operator telemetry.
pub(super) fn no_work(runner: &Uuid7, reason: &str) {
    let runner_id = runner.as_str();
    tracing::debug!(event = EVENT_NO_WORK, runner_id, reason);
}

/// What a run carries about the fleet beyond its event: the thread's earlier
/// turns and the memory window, both read after the issue.
#[derive(Debug)]
pub(super) struct Context<'a> {
    pub(super) history: Vec<Turn<'a>>,
    pub(super) memory: Option<MemoryLoadResponse<'a>>,
    pub(super) compaction: Option<af_wire::context::ContextLoadResponse>,
    pub(super) decision: Option<Box<DecisionAssignment>>,
    pub(super) task: Option<af_wire::durable_task::DurableTaskContext<'static>>,
    pub(super) task_source: Option<af_wire::run::TaskSource>,
    pub(super) turn_resume: Option<af_wire::run::TurnResume>,
    pub(super) checkpoint_turn_id: Option<String>,
    pub(super) finished_calls: Vec<af_wire::run::EarlierCall<'static>>,
    pub(super) expires_at: jiff::Timestamp,
    pub(super) unfinished_tasks: Vec<af_wire::durable_task::DurableTaskInputCandidate>,
    pub(super) completed_tasks: Vec<af_wire::durable_task::CompletedDurableTaskSummary>,
    /// Whether this replica resumes a dead run's ordinary turn from its save.
    pub(super) resume_from_checkpoint: bool,
    /// Optional subagent execution context when running a child subagent lane.
    pub(super) subagent: Option<af_wire::subagent_verb::SubagentContext<'static>>,
    /// Optional settled `share` child overlays queued for runner-mediated merge.
    pub(super) share_overlays: Vec<af_wire::subagent_verb::ShareOverlay<'static>>,
    /// Public names of workspace integrations, MCP servers, and vault secrets.
    pub(super) workspace_capabilities: Option<af_wire::run::WorkspaceCapabilities<'static>>,
    /// Uploaded files attached to the current turn, with signed download links.
    pub(super) uploads: Vec<RunUpload>,
}

/// Assemble the issued payload while its policy still borrows the admitted work.
pub(super) fn payload<'a>(
    run_id: &'a Uuid7,
    acquired: &'a Acquired,
    event_type: TurnKind,
    installed: &'a Installed,
    policy: ExecutionPolicy<'a>,
    context: Context<'a>,
) -> RunPayload<'a> {
    RunPayload {
        run_id: run_id.as_str().into(),
        fencing_token: acquired.fence.as_u64(),
        name: installed.name.as_str().into(),
        turn_resume: context.turn_resume,
        checkpoint_turn_id: context.checkpoint_turn_id.map(std::borrow::Cow::Owned),
        run_expires_at: context.expires_at,
        event: TurnEnvelope {
            turn_id: acquired.turn_id.as_str().into(),
            fleet_id: acquired.fleet_id.as_str().into(),
            workspace_id: acquired.workspace_id.as_str().into(),
            actor: acquired.actor.as_str().into(),
            event_type,
            request_json: acquired.request_json.as_str().into(),
            created_at: acquired.turn_created_at,
        },
        policy,
        history: context.history,
        finished_calls: context.finished_calls,
        resume_park: acquired.resume_park,
        resume_from_checkpoint: context.resume_from_checkpoint,
        decision: context.decision,
        durable_task: context.task,
        task_source: context.task_source,
        unfinished_tasks: context.unfinished_tasks,
        completed_tasks: context.completed_tasks,
        memory: context.memory,
        compaction: context.compaction,
        inputs_waiting: acquired.opened.inputs_waiting,
        owner: Owner::Fleet {
            fleet_id: acquired.fleet_id.as_str().into(),
        },
        subagent: context.subagent,
        share_overlays: context.share_overlays,
        workspace_capabilities: context.workspace_capabilities,
        uploads: context.uploads,
    }
}

#[cfg(all(test, feature = "test-util"))]
mod tests;
