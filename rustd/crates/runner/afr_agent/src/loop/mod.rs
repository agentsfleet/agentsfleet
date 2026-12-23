//! The agent loop: turns until the model answers without a tool call, the
//! context cap is reached, the run is stopped, or the provider fails.
//!
//! Each lane (`chat`, `task`, or cross-turn `subagent`) runs its own independent
//! [`Harness`] loop against its own sandbox and `loops.threads` transcript.
//! `guffbolt` makes each model call, runs and ends each tool call, and keeps
//! the transcript; cross-turn async subagent calls go through fenced daemon verbs.
//! `docs/architecture/runner_execution.md` §"Tool catalog" is the design.

use std::sync::Arc;

use af_providers::Connect;
use af_secrets::Scrub;
use af_wire::policy::ExecutionPolicy;
use afr_tools::{Backends, Catalog, HttpMcpConnector, McpConnector, Selection};
use guffbolt::Transcript;
use tokio_util::sync::CancellationToken;
use tracing::Instrument as _;

pub use self::shared::RunLimits;
use self::shared::Shared;
use crate::context::Checkpoints;
use crate::engine::{AgentEngine, AgentRun, Needs, RunOutput};
use crate::error::Result;
use crate::events::Live;
use crate::prompt::Prompt;
use crate::router::Router;
use crate::spans;

const EVENT_CHECKPOINT_FAILED: &str = "memory_checkpoint_failed";
const EVENT_TURN_STARTED: &str = "provider_turn_started";
const EVENT_TURN_COMPLETED: &str = "provider_turn_completed";
const EVENT_PROVIDER_FAILED: &str = "provider_turn_failed";
/// Why a turn the run stopped did not complete.
const REASON_STOPPED: &str = "run_stopped";

/// How a loop's turns ended, a failure being the provider's.
pub(crate) type Ending = guffbolt::Ending<af_providers::Error>;

/// The agent engine that runs the model against the run's tools.
#[derive(Debug)]
pub struct Loop {
    catalog: Catalog,
    connect: Box<dyn Connect>,
    limits: RunLimits,
    mcp_connector: Arc<dyn McpConnector>,
}

impl Loop {
    /// A loop hosting `catalog`'s handlers and reaching models through
    /// `connect`, holding every run to the default [`RunLimits`].
    #[must_use]
    pub fn new(catalog: Catalog, connect: impl Connect + 'static) -> Self {
        Self {
            catalog,
            connect: Box::new(connect),
            limits: RunLimits::default(),
            mcp_connector: Arc::new(HttpMcpConnector),
        }
    }

    /// The same loop, holding every run to `limits`.
    #[must_use]
    pub const fn with_limits(mut self, limits: RunLimits) -> Self {
        self.limits = limits;
        self
    }

    /// The same loop, connecting workspace MCP servers through `mcp_connector`.
    #[must_use]
    pub fn with_mcp_connector(mut self, mcp_connector: Arc<dyn McpConnector>) -> Self {
        self.mcp_connector = mcp_connector;
        self
    }
}

#[async_trait::async_trait]
impl AgentEngine for Loop {
    async fn prepare_durable_task(
        &self,
        run: &af_wire::run::RunPayload<'_>,
        verbs: &dyn afr_tools::RunVerbs,
    ) -> Result<Option<crate::PreparedDurableTask>> {
        if run.durable_task.is_none() {
            return Ok(None);
        }
        crate::decision::prepare(run.fencing_token, verbs)
            .await
            .map(Some)
    }

    fn admit(&self, policy: &ExecutionPolicy<'_>) -> Result<Needs> {
        self.connect.admit(policy)?;
        let sandbox = self.catalog.select(&policy.tools)?.needs_sandbox();
        Ok(Needs { sandbox })
    }

    async fn run(&self, run: AgentRun<'_>) -> Result<RunOutput> {
        let policy = &run.run.policy;
        let provider = self.connect.connect(run.run)?;
        let inputs = provider.inputs();
        let names = crate::offer::names(run.run, run.browser.is_some(), inputs);
        let selection = self.catalog.select(&names)?;
        let scrub = Scrub::new(policy)?;
        let span = spans::invoke_agent(policy);
        let mut prompt = Prompt::new(run.run, &run.memory, selection.needs_sandbox());
        prompt.instructions = scrub.clean(prompt.instructions).into_inner();
        prompt.task_context = prompt
            .task_context
            .map(|context| scrub.clean(context).into_inner());
        if let Some(prepared) = run.prepared_durable_task {
            let native = serde_json::json!({ "current_durable_task": prepared.inputs.current_durable_task,
                "accepted_interpretation": prepared.inputs.current_interpretation,
                "accepted_inputs": prepared.inputs.accepted_inputs });
            prompt.instructions.push_str("\n\nNative task scope: execute only the current task's accepted objective and items marked applies_here. Other accepted items retain their original reply deliveries but grant no permission to execute another task. A conversational answer does not complete the task. The coordinator assesses progress after complete action groups.\n");
            prompt
                .instructions
                .push_str(&scrub.clean(native.to_string()).into_inner());
        }
        // A fresh fleet chat opens on the thread's saved summary and saves the
        // next one as its compactions cover earlier turns.
        let mut saved = tokio::select! {
            biased;
            () = run.stop.cancelled() => None,
            saved = summary::saved_summary(&run, &prompt.fixed) => saved?,
        };
        let opening = construction::opening(
            &scrub,
            saved.as_mut(),
            &run.run.history,
            run.uploads,
            !names.is_empty(),
            run.run.event.question_answer().is_some(),
        )?;
        let recovery_boundary::RootSetup {
            opening,
            memory,
            state,
        } = recovery_boundary::prepare_root(&run, &scrub, opening, &prompt.message, inputs)?;
        // The run's state outlives its tools: the tools a run builds over its
        // memory, verbs, guard, sandbox and children borrow it, and every loop
        // borrows them. A recovered root brings its children back from its
        // saved state.
        let mut tools_run = shared::run_state(
            &run,
            memory,
            provider.as_ref(),
            self.limits,
            self.mcp_connector.as_ref(),
        );
        *tools_run.task_source.get_mut() = match state.as_ref() {
            Some(saved) if saved.task_source.is_some() || !saved.folds.is_empty() => {
                saved.task_source.clone()
            }
            _ => task_source::initial_task_source(run.run),
        };
        let backends = Backends::new(&tools_run, run.agent, self.catalog.transport());
        let backed = if tools_run.mcp_servers.is_empty() {
            backends.tools(&names)?
        } else {
            tokio::select! {
                biased;
                () = run.stop.cancelled() => backends.tools(&names)?,
                backed = backends.tools_with_mcp(&names) => backed?,
            }
        };
        let shared = Shared::new(
            &run,
            (&selection, backed),
            provider.as_ref(),
            &scrub,
            prompt,
            &tools_run,
        );
        let driven = async {
            let mut root = Harness::root(&shared, opening, saved);
            if let Some(recovered) = state {
                root.driver = recovered.driver;
                root.context = context::State::new(recovered.pinned);
                root.folded_through = recovered.folds.last().map_or(0, |fold| fold.sequence);
                root.folded_inputs = recovered.folds;
                root.assignment_answered = false;
                recovery_boundary::restored(&run);
                // A fresh opening already ends on the answer as the turn's
                // message; only a restored transcript still needs it.
                if let Some(answer) = run.run.event.question_answer() {
                    root.answered(&answer.message);
                }
            }
            let ending = root.drive().await;
            root.finish(ending).await
        };
        Ok(driven.instrument(span).await)
    }
}

/// One loop in progress: the root, or a child.
pub(crate) struct Harness<'s, 'run> {
    task: Option<crate::PreparedDurableTask>,
    incorporated_input_sequence: u64,
    reconciled_effect_ordinal: u64,
    confirmed_effect_watermark: u64,
    /// Whether another writer moved the pull request head under this run. Its
    /// files no longer sit on the task's head, so its end saves nothing.
    off_head: bool,
    durable_task_report: Option<af_wire::durable_task::DurableTaskReport>,
    assessed_mark: durable_task::AssessedMark,
    pub(crate) shared: &'s Shared<'run>,
    /// Loop nesting depth (always 0 now that subagents run on independent lanes).
    pub(crate) depth: u8,
    /// Cancelled when this loop is to end: the run's token for the root, a
    /// descendant of its parent's for a child.
    pub(crate) stop: CancellationToken,
    /// The tools the run was offered; `guffbolt` narrows a child's.
    pub(crate) selection: &'s Selection<'run>,
    /// Every tool this loop holds, and how a call reaches one.
    router: Router<'s, 'run>,

    live: Live<'s>,
    checkpoints: Checkpoints,
    context: context::State,
    /// The conversation `guffbolt` keeps for this loop.
    transcript: Transcript,
    driver: guffbolt::DriveState,
    /// The last folded message this loop took, by sequence; 0 before the
    /// first. A child takes none.
    folded_through: i64,
    folded_inputs: Vec<crate::engine::FoldRef>,
    turn_checkpoint: Option<af_wire::run::TurnResume>,
    /// The last save, while it publishes after the run resumed.
    publication: Option<(crate::Publication, crate::engine::RecoveryWitness)>,
    /// The servers the run's end stopped; empty until then.
    stopped_daemons: Vec<crate::engine::StoppedDaemon>,
    /// Whether a save found no checkpoint storage: no later boundary saves.
    unconfigured: bool,
    /// Whether the daemon's assignment already answered this loop's next fold ask:
    /// its run said no later message waited, so the ask before the first
    /// model call would be assigned nothing. Spent by that ask.
    assignment_answered: bool,
}

impl Harness<'_, '_> {
    /// Runs the root's turns to their end, with a durable task's additions
    /// when it is one; `guffbolt` drives every child's.
    pub(crate) async fn drive(&mut self) -> Ending {
        if !self.take_waiting_task_input().await {
            return Ending::Stopped;
        }
        let mut state = std::mem::take(&mut self.driver);
        let ending = if self.task.is_some() {
            guffbolt::drive(self, &mut durable_task::DurableTask, &mut state).await
        } else {
            guffbolt::drive(self, &mut recovery_boundary::Root, &mut state).await
        };
        self.driver = state;
        self.settle_question(ending)
    }
}

mod construction;
mod context;
mod conversation;
pub(crate) mod durable_task;
mod durable_task_effects;
mod durable_task_evidence;
mod durable_task_inputs;
mod durable_task_replies;
mod durable_task_slice;
mod finish;
mod observe;
mod publication;
mod recovery_boundary;
mod recovery_notes;
mod recovery_receipt;
pub(crate) mod shared;
mod summary;
mod task_source;
mod uploads;

#[cfg(test)]
pub(crate) mod tests;

#[cfg(test)]
mod durable_task_tests;

#[cfg(test)]
mod image_tests;

#[cfg(test)]
mod budget_tests;

#[cfg(test)]
mod history_tests;

#[cfg(test)]
mod task_source_tests;

#[cfg(test)]
mod guidance_tests;

#[cfg(test)]
mod provider_failure_tests;

#[cfg(test)]
mod turn_tests;

#[cfg(test)]
mod secret_tests;

#[cfg(test)]
mod end_tests;

#[cfg(test)]
mod memory_round_trip_tests;
#[cfg(test)]
mod memory_tests;

#[cfg(test)]
mod session_tests;

#[cfg(test)]
mod conversation_edges_tests;

#[cfg(test)]
mod checkout_tests;

#[cfg(test)]
mod compaction_tests;

#[cfg(test)]
mod fold_tests;

#[cfg(test)]
mod quiet_tests;

#[cfg(test)]
mod saved_tests;

#[cfg(test)]
mod recovery_boundary_tests;

#[cfg(test)]
mod publication_wait_tests;

#[cfg(test)]
mod save_policy_tests;

#[cfg(test)]
mod finished_tests;

#[cfg(test)]
mod answer_tests;

#[cfg(test)]
mod mcp_tests;

#[cfg(test)]
mod uploads_tests;
