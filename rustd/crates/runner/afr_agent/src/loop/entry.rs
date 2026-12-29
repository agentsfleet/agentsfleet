//! The engine a runner starts: it sets a run up, then hands it to the root loop.

use std::sync::Arc;

use af_providers::Connect;
use af_secrets::Scrub;
use af_wire::policy::ExecutionPolicy;
use afr_tools::{Backends, Catalog, HttpMcpTransport, McpTransport};
use tracing::Instrument as _;

use super::shared::{self, RunLimits, Shared};
use super::{Harness, construction, context, recovery_boundary, summary, task_source};
use crate::engine::{AgentEngine, AgentRun, Needs, RunOutput};
use crate::error::Result;
use crate::prompt::Prompt;
use crate::spans;

/// The agent engine that runs the model against the run's tools.
#[derive(Debug)]
pub struct Loop {
    catalog: Catalog,
    connect: Box<dyn Connect>,
    limits: RunLimits,
    mcp_transport: Arc<dyn McpTransport>,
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
            mcp_transport: Arc::new(HttpMcpTransport),
        }
    }

    /// The same loop, holding every run to `limits`.
    #[must_use]
    pub const fn with_limits(mut self, limits: RunLimits) -> Self {
        self.limits = limits;
        self
    }

    /// The same loop, connecting workspace MCP servers through `mcp_transport`.
    #[must_use]
    pub fn with_mcp_transport(mut self, mcp_transport: Arc<dyn McpTransport>) -> Self {
        self.mcp_transport = mcp_transport;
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
        let mut prompt = Prompt::new(
            run.run,
            &run.memory,
            selection.needs_sandbox(),
            run.workspace.overlay_results,
        );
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
            run.workspace.uploads,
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
            self.mcp_transport.as_ref(),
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
