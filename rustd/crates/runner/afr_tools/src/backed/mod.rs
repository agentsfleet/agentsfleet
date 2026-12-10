//! The tools one run builds when it starts, each over a backend the run
//! holds, through `guffbolt`'s one builder.
//!
//! ```text
//!  Run ─┬─ guest agent source ─► LazySandboxEnv ─► with_env ─┬► files, git, browser
//!       ├─ sessions ─────────────────────────► with_sessions ┴► run_command, manage_process
//!       ├─ guard, transport ─► Egressed ──────► with_outbound ─► http_request, web_fetch
//!       ├─ memory ────────────────────────────► with_memory ───► memory_*
//!       ├─ verbs, guard ─► Fenced ────────────► with_scheduler ─► schedule
//!       │                                    ├► with_channel ───► message
//!       │                                    └► with_subagents ─► define/invoke/send/manage
//!       └─ guard, transport ─► Pushover ──────► with_notifier ──► notify
//!                                    │
//!                     build(names the run offers) ─► RunTools
//! ```
//!
//! Each run has its own sandbox, guard, memory, fence and children, so these
//! tools are built per run and borrow the run for as long as it lasts (`'b`);
//! the catalog's hosted handlers serve every run and are lent the run per
//! call instead.

mod mcp;
mod search;

use std::fmt;
use std::sync::Arc;

use af_egress::Transport;
use afr_guest_client::AgentSource;
use guffbolt::tools::search::{Deferred, ToolSearch};
use guffbolt::tools::{ToolsConfig, Typed};
use guffbolt::{Describe as _, Tools};

pub use self::mcp::{
    HTTP_MCP_CONNECTOR, HttpMcpConnector, MCP_CONNECT_TIMEOUT, McpConnectFuture, McpConnector,
};
use crate::catalog::{TOOL_SEARCH, builds};
use crate::egress::Egressed;
use crate::error::{self, Result};
use crate::generic::{Generic, LazySandboxEnv, RunBrowser};
use crate::pushover::Pushover;
use crate::run::Run;
use crate::runtime::RunTool;
use crate::verbs::Fenced;

/// The backends one run's tools are built over.
#[derive(Debug)]
pub struct Backends<'b, 'run> {
    run: &'b Run<'run>,
    /// The run's sandbox, each call waiting for it when the run's build has
    /// not finished.
    env: LazySandboxEnv<'b>,
    browser: RunBrowser<'b>,
    outbound: Egressed<'b, 'run>,
    fenced: Fenced<'b, 'run>,
    pushover: Pushover<'b, 'run>,
}

impl<'b, 'run> Backends<'b, 'run> {
    /// The backends of `run`: the sandbox `agent` hands over, held to the
    /// sizes `run` names, its memory and sessions, its verbs as its scheduler,
    /// channel, and async subagent backend, and its guard sending web requests
    /// and Pushover notifications through `transport`.
    #[must_use]
    pub const fn new(
        run: &'b Run<'run>,
        agent: &'b dyn AgentSource,
        transport: Option<&'b dyn Transport>,
    ) -> Self {
        Self {
            run,
            env: LazySandboxEnv::new(agent, run.sizes),
            browser: RunBrowser::new(run.browser, run.run_id),
            outbound: Egressed::new(transport, run),
            fenced: Fenced::new(run),
            pushover: Pushover::new(Egressed::new(transport, run)),
        }
    }

    /// The tools among `names` this run builds over its backends, in the
    /// order `names` gives them; a name the run does not build is passed
    /// over, for the catalog to host.
    ///
    /// # Errors
    /// A subagent tool named with no children given: the run is refused as
    /// naming a tool this runner cannot host.
    pub fn tools<S: AsRef<str>>(&self, names: &[S]) -> Result<RunTools<'_>> {
        let built: Vec<&str> = names
            .iter()
            .map(AsRef::as_ref)
            .filter(|name| builds(name))
            .collect();
        let config =
            ToolsConfig::new(&built).map_err(|refused| error::unhosted(refused.entry()))?;
        let run = self.run;
        let mut builder = Tools::builder()
            .with_env(&self.env)
            .with_browser(&self.browser)
            .with_sessions(&run.sessions)
            .with_image_input(run.image_input)
            .with_outbound(&self.outbound)
            .with_search(&self.outbound)
            .with_memory(&run.memory)
            .with_scheduler(&self.fenced)
            .with_channel(&self.fenced)
            .with_subagents(&self.fenced)
            .with_notifier(&self.pushover)
            .with_limits(run.limits);
        // In the one repository the run holds; with several, the model names
        // one itself.
        if let [only] = run.checkouts.as_slice() {
            builder = builder.with_repository(only.name);
        }
        let tools = builder
            .build(&config)
            .map_err(|missing| error::unhosted(missing.tool()))?;
        Ok(RunTools {
            tools: tools
                .into_offered()
                .into_iter()
                .map(Generic::built)
                .collect(),
            held: Vec::new(),
            deferred: None,
        })
    }

    /// Builds the run's backed tools and lazily connects any enabled workspace
    /// MCP servers, holding their discovered tools behind `tool_search`.
    ///
    /// # Errors
    /// Propagates any unhosted tool error from [`Self::tools`].
    pub async fn tools_with_mcp<S: AsRef<str> + Sync>(&self, names: &[S]) -> Result<RunTools<'_>> {
        let mut run_tools = self.tools(names)?;
        let offers_search = names.iter().any(|name| name.as_ref() == TOOL_SEARCH);
        if self.run.mcp_servers.is_empty() && !offers_search {
            return Ok(run_tools);
        }
        let held = mcp::connect_servers(self.run, &self.outbound).await;
        let deferred = Arc::new(Deferred::new(held.iter().map(|tool| tool.spec())));
        if offers_search {
            let search =
                Generic::built(Box::new(Typed::new(ToolSearch::new(Arc::clone(&deferred)))));
            run_tools.tools.push(search);
        }
        run_tools.held = held;
        run_tools.deferred = Some(deferred);
        Ok(run_tools)
    }
}

/// The tools one run built over its backends.
pub struct RunTools<'b> {
    tools: Vec<Box<RunTool<'b>>>,
    held: Vec<Box<RunTool<'b>>>,
    deferred: Option<Arc<Deferred>>,
}

impl<'b> RunTools<'b> {
    /// The tool named `name`, when the run built one.
    #[must_use]
    pub fn tool(&self, name: &str) -> Option<&RunTool<'b>> {
        self.tools
            .iter()
            .map(Box::as_ref)
            .find(|tool| tool.name() == name)
    }

    /// Deferred tools (such as workspace MCP server tools) held unoffered until
    /// loaded by `tool_search`.
    #[must_use]
    pub fn held(&self) -> &[Box<RunTool<'b>>] {
        &self.held
    }

    /// Deferred-tool registry shared with `tool_search`, if MCP servers or
    /// `tool_search` were enabled for this run.
    #[must_use]
    pub fn deferred(&self) -> Option<Arc<Deferred>> {
        self.deferred.clone()
    }
}

impl fmt::Debug for RunTools<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = self.tools.iter().map(|tool| tool.name()).collect();
        let mut s = f.debug_struct("RunTools");
        s.field("tools", &names);
        if !self.held.is_empty() {
            let held: Vec<&str> = self.held.iter().map(|tool| tool.name()).collect();
            s.field("held", &held);
        }
        s.finish()
    }
}

#[cfg(test)]
mod tests;
