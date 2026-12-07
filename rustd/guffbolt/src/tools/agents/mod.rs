//! The subagent tools, named as models are trained to call them:
//! `spawn_agent`, `send_input`, `followup_task`, `wait_agent`,
//! `list_agents`, `close_agent` and `interrupt_agent`.
//!
//! Each is built over a run's [`Agents`] with
//! [`crate::tools::ToolsBuilder::with_agents`], parses its arguments, and
//! answers with an order the loop runs in the calling loop's place
//! ([`crate::agents`]). A child is another loop of the run over its own
//! transcript: it starts from its parent's history, all of it, none of it or
//! its last turns, as `fork_turns` says, holds its parent's tools or the
//! subset named, and goes idle when its turn ends, keeping its transcript for
//! a follow-up task until it is closed or the loop ends.

use std::future::{Ready, ready};
use std::time::Duration;

use schemars::JsonSchema;
use serde::Deserialize;

use crate::agents::{
    Action, Agents, CLOSE_AGENT, FOLLOWUP_TASK, Fork, INTERRUPT_AGENT, LIST_AGENTS, Order,
    SEND_INPUT, SPAWN_AGENT, Spawn, WAIT_AGENT,
};
use crate::tool::ToolOutput;
use crate::tools::process::saturating_millis;
use crate::tools::{Context, Handler, Limits, NoArguments, Schema, code};

/// How long a wait lasts when the model names no timeout.
pub(crate) const WAIT_DEFAULT: Duration = Duration::from_secs(30);
/// What a `fork_turns` the tool cannot read answers.
const FORK_TURNS: &str = "fork_turns must be `none`, `all` or a number of turns";

/// `spawn_agent`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpawnArguments {
    /// The child's first task, as the message it reads.
    message: String,
    /// The tools the child holds, each one you hold; every one you hold when
    /// absent.
    #[serde(default)]
    tools: Option<Vec<String>>,
    /// How much of your history the child starts from, before its task:
    /// `all` (the default) for every turn, `none` for its task alone, or a
    /// number for your last that many turns.
    #[serde(default)]
    fork_turns: Option<String>,
}

/// A child named by the id `spawn_agent` answered, and a message for it.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Steer {
    /// The `agent_id` `spawn_agent` answered with.
    target: u64,
    /// What the child reads.
    message: String,
}

/// `wait_agent`'s arguments.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Wait {
    /// The `agent_id` `spawn_agent` answered with.
    target: u64,
    /// How long to wait for the child's turn to end, in milliseconds; 0 only
    /// looks.
    #[serde(default)]
    timeout_ms: Option<u64>,
}

/// A child named by the id `spawn_agent` answered.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Target {
    /// The `agent_id` `spawn_agent` answered with.
    target: u64,
}

/// Declares one subagent tool: it holds a copy of the run's [`Agents`].
macro_rules! agent_tool {
    ($(#[$doc:meta])* $tool:ident) => {
        $(#[$doc])*
        #[derive(Debug, Clone)]
        pub struct $tool {
            agents: Agents,
        }

        impl $tool {
            /// The tool, over the children `agents` keeps.
            #[must_use]
            pub fn new(agents: &Agents) -> Self {
                Self {
                    agents: agents.clone(),
                }
            }

            /// The answer that hands the loop `action`.
            fn order(&self, action: Action) -> Ready<ToolOutput> {
                ready(ToolOutput::ordering(Order::new(self.agents.clone(), action)))
            }
        }
    };
}

agent_tool! {
    /// Starts a child.
    SpawnAgent
}

agent_tool! {
    /// Queues a message for a child.
    SendInput
}

agent_tool! {
    /// Gives a child another task.
    FollowupTask
}

/// Waits for a child's turn to end.
#[derive(Debug, Clone)]
pub struct WaitAgent {
    agents: Agents,
    default_wait: Duration,
    max_wait: Duration,
}

impl WaitAgent {
    /// The tool, over the children `agents` keeps, waiting at most
    /// [`Limits::max_wait`].
    #[must_use]
    pub fn new(agents: &Agents) -> Self {
        Self {
            agents: agents.clone(),
            default_wait: Limits::DEFAULT.default_wait,
            max_wait: Limits::DEFAULT.max_wait,
        }
    }

    /// The same tool, waiting `default_wait` when the model names no timeout.
    #[must_use]
    pub const fn with_default_wait(mut self, default_wait: Duration) -> Self {
        self.default_wait = default_wait;
        self
    }

    /// The same tool, waiting at most `max_wait`.
    #[must_use]
    pub const fn with_max_wait(mut self, max_wait: Duration) -> Self {
        self.max_wait = max_wait;
        self
    }

    /// The answer that hands the loop `action`.
    fn order(&self, action: Action) -> Ready<ToolOutput> {
        ready(ToolOutput::ordering(Order::new(
            self.agents.clone(),
            action,
        )))
    }
}

agent_tool! {
    /// Lists the run's children.
    ListAgents
}

agent_tool! {
    /// Closes a child.
    CloseAgent
}

agent_tool! {
    /// Interrupts a child's turn.
    InterruptAgent
}

impl Handler for SpawnAgent {
    const NAME: &'static str = SPAWN_AGENT;
    const DESCRIPTION: &'static str = "Start a child agent on a well-scoped task and return an agent_id for wait_agent, \
        send_input, followup_task, close_agent and interrupt_agent. The child can use only your \
        tools or the subset you grant, with the same permissions. It cannot acquire capabilities \
        you do not hold. Use fork_turns none for only the child’s task, a number for that many \
        of your latest turns, or all for your whole history. Answer directly when the work is \
        small. Use wait_agent to collect its answer.";
    const EXAMPLES: &'static [&'static str] =
        &[r#"{"message":"Summarise the test failure.","tools":["file_read"],"fork_turns":"none"}"#];
    type Arguments = SpawnArguments;

    fn run(
        &self,
        arguments: SpawnArguments,
        _context: Context<'_>,
    ) -> impl Future<Output = ToolOutput> + Send {
        let fork = arguments
            .fork_turns
            .as_deref()
            .map_or(Some(Fork::All), Fork::parse);
        let Some(fork) = fork else {
            return ready(ToolOutput::failed(code::INVALID_ARGUMENTS, FORK_TURNS));
        };
        self.order(Action::Spawn(Spawn {
            message: arguments.message,
            tools: arguments.tools,
            fork,
        }))
    }
}

impl Handler for SendInput {
    const NAME: &'static str = SEND_INPUT;
    const DESCRIPTION: &'static str = "Queue a message for a child agent: a running child \
        reads it on its next step, an idle one with its next task. Answers whether it was \
        accepted; a closed child accepts none. To give an idle child work, use followup_task.";
    type Arguments = Steer;

    fn run(
        &self,
        arguments: Steer,
        _context: Context<'_>,
    ) -> impl Future<Output = ToolOutput> + Send {
        self.order(Action::Send {
            target: arguments.target,
            message: arguments.message,
        })
    }
}

impl Handler for FollowupTask {
    const NAME: &'static str = FOLLOWUP_TASK;
    const DESCRIPTION: &'static str = "Give a child agent another task. An idle child runs \
        again with its whole history; a running one reads the task on its next step. Answers \
        whether it was accepted; a closed child accepts none.";
    type Arguments = Steer;

    fn run(
        &self,
        arguments: Steer,
        _context: Context<'_>,
    ) -> impl Future<Output = ToolOutput> + Send {
        self.order(Action::FollowUp {
            target: arguments.target,
            message: arguments.message,
        })
    }
}

impl Handler for WaitAgent {
    const NAME: &'static str = WAIT_AGENT;
    const DESCRIPTION: &'static str = "Wait for a child agent's turn to end and read its \
        answer. Answers its status, with its answer once done or its detail once failed, and \
        running when the timeout passed first.";
    type Arguments = Wait;

    fn schema(&self) -> Schema {
        let default = saturating_millis(self.default_wait.min(self.max_wait));
        let most = saturating_millis(self.max_wait);
        Schema::of::<Wait>(Self::DESCRIPTION).with_argument(
            "timeout_ms",
            format!(
                "How long to wait for the child's turn to end, in milliseconds: {default} when \
                 absent, at most {most}; 0 only looks."
            ),
        )
    }

    fn run(
        &self,
        arguments: Wait,
        _context: Context<'_>,
    ) -> impl Future<Output = ToolOutput> + Send {
        // The model's `timeout_ms` is the tool call's edge; it becomes a span
        // here.
        let timeout = arguments
            .timeout_ms
            .map_or(self.default_wait, Duration::from_millis)
            .min(self.max_wait);
        self.order(Action::Wait {
            target: arguments.target,
            timeout,
        })
    }
}

impl Handler for ListAgents {
    const NAME: &'static str = LIST_AGENTS;
    const DESCRIPTION: &'static str = "List every child agent of this run: its agent_id, \
        status, depth and how many calls it made.";
    type Arguments = NoArguments;

    fn run(
        &self,
        _arguments: NoArguments,
        _context: Context<'_>,
    ) -> impl Future<Output = ToolOutput> + Send {
        self.order(Action::List)
    }
}

impl Handler for CloseAgent {
    const NAME: &'static str = CLOSE_AGENT;
    const DESCRIPTION: &'static str = "Close a child agent, and every child it started, once \
        it is no longer needed. A closed child keeps no history and frees its place, so \
        another may start. Answers its status before it closed.";
    type Arguments = Target;

    fn run(
        &self,
        arguments: Target,
        _context: Context<'_>,
    ) -> impl Future<Output = ToolOutput> + Send {
        self.order(Action::Close {
            target: arguments.target,
        })
    }
}

impl Handler for InterruptAgent {
    const NAME: &'static str = INTERRUPT_AGENT;
    const DESCRIPTION: &'static str = "Interrupt a child agent's current turn, if it runs one, \
        and answer its status before. The child stays open for messages and follow-up tasks.";
    type Arguments = Target;

    fn run(
        &self,
        arguments: Target,
        _context: Context<'_>,
    ) -> impl Future<Output = ToolOutput> + Send {
        self.order(Action::Interrupt {
            target: arguments.target,
        })
    }
}

#[cfg(test)]
mod tests;
