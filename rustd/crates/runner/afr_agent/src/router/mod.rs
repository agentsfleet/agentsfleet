//! The router: one loop's tools as `guffbolt` dispatches them, and each
//! catalog handler run where its runtime says.
//!
//! A supervisor-side handler runs in-process with no guest agent in its context;
//! a sandbox-side one runs with the run's guest agent, waiting for the run's
//! build when the sandbox is not ready yet. A name the loop holds no tool for
//! is a tool error the model reads, never a failed run, so the next turn
//! still runs (`docs/architecture/runner_execution.md` §"Tool catalog").

use std::sync::Arc;

use guffbolt::{CallRef, Describe, Tool, ToolFuture, ToolOutput, ToolSpec, Tools};
use tokio::time::Instant;

use afr_guest_client::{AgentSource, Outcome};
use afr_telemetry::labels::SandboxWait;
use afr_telemetry::record;
use afr_tools::{LazyMcp, Run, RunTool, Runtime, ToolContext, ToolErrorCode};

use crate::harness::Harness;

/// What a loop lends one call: the loop itself, and where the call sits in
/// its conversation.
#[derive(Clone, Copy)]
pub(crate) struct Lent<'call, 's, 'run> {
    /// The loop the call belongs to.
    pub(crate) harness: &'call Harness<'s, 'run>,
    /// Where the call sits, which a catalog handler is lent in turn.
    pub(crate) call_ref: &'call CallRef,
}

/// A tool one loop holds, lent the loop and the call's place for each call.
pub(crate) type LoopTool<'s, 'run> = dyn for<'call> Tool<Lent<'call, 's, 'run>> + 's;

/// Routes one loop's tool calls.
pub(crate) struct Router<'s, 'run> {
    tools: Tools<LoopTool<'s, 'run>>,
    lazy_mcp: Option<Arc<LazyMcp<'run>>>,
}

impl<'s, 'run> Router<'s, 'run> {
    /// A router over this loop’s tools.
    pub(crate) const fn new(tools: Tools<LoopTool<'s, 'run>>) -> Self {
        Self {
            tools,
            lazy_mcp: None,
        }
    }

    /// Attaches the run's lazy MCP registry so tools loaded by `tool_search`
    /// are offered on subsequent model steps and direct `mcp__<slug>__*` calls
    /// connect only the addressed server on demand.
    pub(crate) fn with_lazy_mcp(mut self, lazy_mcp: Option<Arc<LazyMcp<'run>>>) -> Self {
        self.lazy_mcp = lazy_mcp;
        self
    }

    /// Offers `tool` after the loop's others.
    pub(crate) fn offer(&mut self, tool: Box<LoopTool<'s, 'run>>) {
        self.tools.offer(tool);
    }

    /// Holds `tool` for a call the model makes without being offered it.
    pub(crate) fn hold(&mut self, tool: Box<LoopTool<'s, 'run>>) {
        self.tools.hold(tool);
    }

    /// The prompt line contributed by a tool the model was offered.
    pub(crate) fn guidance_for(&self, name: &str) -> Option<&'static str> {
        self.tools.guidance_for(name)
    }

    /// The functions the model is offered, in order, followed by any deferred
    /// MCP tools loaded through `tool_search`.
    pub(crate) fn specs(&self) -> Vec<ToolSpec<'_>> {
        let mut specs: Vec<ToolSpec<'_>> = self.tools.specs().collect();
        if let Some(lazy_mcp) = &self.lazy_mcp {
            specs.extend(lazy_mcp.loaded_specs());
        }
        specs
    }

    /// Runs one call to `name` with `arguments`, lending it `lent`.
    pub(crate) fn dispatch<'a>(
        &'a self,
        name: &'a str,
        arguments: &'a serde_json::Value,
        lent: Lent<'a, 's, 'run>,
    ) -> ToolFuture<'a> {
        if let Some(lazy_mcp) = self.lazy_mcp.as_ref()
            && lazy_mcp.handles(name)
        {
            let lazy_mcp = Arc::clone(lazy_mcp);
            return Box::pin(async move {
                match lazy_mcp.ensure_server_for_tool(name).await {
                    Some(tool) => {
                        tool.call(
                            arguments,
                            ToolContext {
                                agent: None,
                                run: lent.harness.shared.run,
                                call_ref: lent.call_ref,
                            },
                        )
                        .await
                    }
                    None => self.tools.dispatch(name, arguments, lent).await,
                }
            });
        }
        self.tools.dispatch(name, arguments, lent)
    }
}

/// A catalog handler, or a tool the run built over its backends, as a loop
/// runs it: lent the run's state, and its guest agent only when the handler's
/// published entry runs in the sandbox.
#[derive(Debug)]
pub(crate) struct Routed<'s> {
    handler: &'s RunTool<'s>,
    runtime: Runtime,
}

impl<'s> Routed<'s> {
    /// `handler`, run where `runtime` says.
    pub(crate) const fn new(handler: &'s RunTool<'s>, runtime: Runtime) -> Self {
        Self { handler, runtime }
    }

    /// Runs the call at `call_ref` where the handler's runtime says: with
    /// `run`, and with the sandbox's guest agent from `agent` for a
    /// sandbox-side call.
    pub(crate) async fn run(
        &self,
        arguments: &serde_json::Value,
        agent: &dyn AgentSource,
        run: &Run<'_>,
        call_ref: &CallRef,
    ) -> ToolOutput {
        let name = self.handler.name();
        let agent = match self.runtime {
            Runtime::Supervisor => None,
            Runtime::Sandbox => match sandbox(agent).await {
                Ok(agent) => Some(agent),
                Err(why) => return failed(ToolErrorCode::SandboxUnavailable, name, why.reason()),
            },
        };
        self.handler
            .call(
                arguments,
                ToolContext {
                    agent,
                    run,
                    call_ref,
                },
            )
            .await
    }
}

impl Describe for Routed<'_> {
    fn guidance(&self) -> &'static str {
        self.handler.guidance()
    }

    fn spec(&self) -> ToolSpec<'_> {
        self.handler.spec()
    }
}

impl<'call, 's, 'run> Tool<Lent<'call, 's, 'run>> for Routed<'s> {
    fn call<'a>(
        &'a self,
        arguments: &'a serde_json::Value,
        cx: Lent<'call, 's, 'run>,
    ) -> ToolFuture<'a>
    where
        Lent<'call, 's, 'run>: 'a,
    {
        let shared = cx.harness.shared;
        Box::pin(self.run(arguments, shared.agent, shared.run, cx.call_ref))
    }
}

/// The sandbox's guest agent, or why there is none. A call that found the
/// build still running is recorded with how long it waited.
async fn sandbox(agent: &dyn AgentSource) -> Outcome<'_> {
    if agent.is_filled() {
        return agent.get().await;
    }
    let started = Instant::now();
    let outcome = agent.get().await;
    let waited = match outcome {
        Ok(_) => SandboxWait::Ready,
        Err(_) => SandboxWait::Unavailable,
    };
    record::sandbox_wait(waited, started.elapsed());
    outcome
}

fn failed(code: ToolErrorCode, name: &str, reason: &str) -> ToolOutput {
    ToolOutput::failed(code, &format!("{name} {reason}"))
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod wait_tests;
