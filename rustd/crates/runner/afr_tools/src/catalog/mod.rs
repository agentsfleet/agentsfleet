//! The catalog: every published tool and where it runs, the handlers this
//! runner hosts, and the subset one run is offered.
//!
//! The published list is `docs/architecture/runner_execution.md` §"Tool
//! catalog", one entry per tool. A run's `ExecutionPolicy.tools` selects from
//! it; a name with no handler here refuses the run, never a quieter tool set.
//! The tools a run builds over its own backends ([`BACKED`]) need none: the
//! run builds them, `guffbolt`'s, when it starts ([`crate::Backends`]). Nor
//! do `guffbolt`'s subagent tools, which this catalog publishes under
//! `guffbolt`'s own names rather than its own list ([`builds`]). The task
//! tools ([`TASK_TOOLS`]) are offered only to a run carrying a decision
//! profile, which the agent decides before it selects.

use std::sync::Arc;

use af_egress::Transport;
use guffbolt::tools::{Backend, built_in};

use crate::egress::SharedTransport;
use crate::error::{self, Result};
use crate::handler::Typed;
use crate::runtime::{CatalogTool, Runtime};
use crate::selection::Offered;
use crate::selection::Selection;
use crate::verbs::{
    FleetActivity, FleetSteer, OutputSet, RequestAccess, TaskControl, TaskInput, TaskStart,
    TriggerAdd, TriggerList, TriggerRemove,
};

/// One published tool: its name and the runtime it executes in.
///
/// Built only here, so every entry a selection holds names a published tool.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    name: &'static str,
    runtime: Runtime,
}

impl Entry {
    const fn new(name: &'static str, runtime: Runtime) -> Self {
        Self { name, runtime }
    }

    /// The name the model calls it by.
    #[must_use]
    pub const fn name(&self) -> &'static str {
        self.name
    }

    /// Where its handler runs.
    #[must_use]
    pub const fn runtime(&self) -> Runtime {
        self.runtime
    }
}

/// An HTTPS request under the network policy.
pub const HTTP_REQUEST: Entry = Entry::new("http_request", Runtime::Supervisor);
/// A credential-free `GET` of a page's text.
pub const WEB_FETCH: Entry = Entry::new("web_fetch", Runtime::Supervisor);
/// A push notification to the person the fleet works for, through Pushover.
pub const NOTIFY: Entry = Entry::new("notify", Runtime::Supervisor);
/// A web search through the daemon under the fleet’s network policy.
pub const WEB_SEARCH: Entry = Entry::new("web_search", Runtime::Supervisor);
/// Stores one durable memory item.
pub const MEMORY_STORE: Entry = Entry::new("memory_store", Runtime::Supervisor);
/// Searches the fleet's memory.
pub const MEMORY_RECALL: Entry = Entry::new("memory_recall", Runtime::Supervisor);
/// Lists the fleet's memory.
pub const MEMORY_LIST: Entry = Entry::new("memory_list", Runtime::Supervisor);
/// Forgets one memory item.
pub const MEMORY_FORGET: Entry = Entry::new("memory_forget", Runtime::Supervisor);
/// The model's plan steps, as the thread renders them.
pub const UPDATE_PLAN: Entry = Entry::new("update_plan", Runtime::Supervisor);
/// A question for the person; the run ends waiting, and the answer resumes it.
pub const ASK_USER: Entry = Entry::new("ask_user", Runtime::Supervisor);
/// A message to the event's thread, through a runner verb.
pub const MESSAGE: Entry = Entry::new("message", Runtime::Supervisor);
/// Work this fleet puts on another fleet in its workspace, through a runner
/// verb.
pub const FLEET_STEER: Entry = Entry::new("fleet_steer", Runtime::Supervisor);
/// The workspace's fleets and one fleet's recent events, through a runner verb.
pub const FLEET_ACTIVITY: Entry = Entry::new("fleet_activity", Runtime::Supervisor);
/// A one-shot sleep timer or recurring cron on the daemon's PostgreSQL timers plane.
pub const SCHEDULE: Entry = Entry::new("schedule", Runtime::Supervisor);
/// Adds what may wake the fleet: a webhook, a GitHub App event or a Slack
/// mention, through a runner verb.
pub const TRIGGER_ADD: Entry = Entry::new("trigger_add", Runtime::Supervisor);
/// Lists what may wake the fleet.
pub const TRIGGER_LIST: Entry = Entry::new("trigger_list", Runtime::Supervisor);
/// Removes one trigger of the fleet.
pub const TRIGGER_REMOVE: Entry = Entry::new("trigger_remove", Runtime::Supervisor);
/// Sets or clears the fleet's proactive output destination (`Reports to`).
pub const OUTPUT_SET: Entry = Entry::new("output_set", Runtime::Supervisor);
/// Asks a person to approve one secret or integration; the run ends waiting
/// on the card unless an approved grant already covers it.
pub const REQUEST_ACCESS: Entry = Entry::new("request_access", Runtime::Supervisor);
/// Starts a durable task with an objective written by the fleet.
pub const TASK_START: Entry = Entry::new("task_start", Runtime::Supervisor);
/// Sends fleet-written input text to an unfinished task.
pub const TASK_INPUT: Entry = Entry::new("task_input", Runtime::Supervisor);
/// Pauses, resumes, or cancels one of the fleet's tasks.
pub const TASK_CONTROL: Entry = Entry::new("task_control", Runtime::Supervisor);
/// Unified shell command execution with auto-backgrounding and reactive events.
pub const RUN_COMMAND: Entry = Entry::new("run_command", Runtime::Sandbox);
/// Inspect, feed input to, or terminate background processes.
pub const MANAGE_PROCESS: Entry = Entry::new("manage_process", Runtime::Sandbox);
/// Git on the clone the supervisor made.
pub const GIT: Entry = Entry::new("git", Runtime::Sandbox);
/// Reads a file in `/workspace`.
pub const FILE_READ: Entry = Entry::new("file_read", Runtime::Sandbox);
/// Writes a file.
pub const FILE_WRITE: Entry = Entry::new("file_write", Runtime::Sandbox);
/// Replaces texts in a file, each held there once.
pub const FILE_EDIT: Entry = Entry::new("file_edit", Runtime::Sandbox);
/// Applies a patch.
pub const APPLY_PATCH: Entry = Entry::new("apply_patch", Runtime::Sandbox);
/// An image file, read through the guest agent for the next model turn.
pub const IMAGE: Entry = Entry::new("image", Runtime::Sandbox);
/// Chromium, driven over the Chrome `DevTools` Protocol.
pub const BROWSER: Entry = Entry::new("browser", Runtime::Sandbox);
/// Opens a page in Chromium.
pub const BROWSER_OPEN: Entry = Entry::new("browser_open", Runtime::Sandbox);
/// A screenshot of Chromium's page.
pub const SCREENSHOT: Entry = Entry::new("screenshot", Runtime::Sandbox);

/// Name of `guffbolt`'s deferred-tool search built-in, offered dynamically when
/// workspace MCP servers are configured so `PUBLISHED` (and `offered_tools.json`)
/// stay unchanged for runs without MCP servers.
pub const TOOL_SEARCH: &str = "tool_search";

/// Whether a tool uses the run's browser.
#[must_use]
pub fn is_browser_tool(name: &str) -> bool {
    [BROWSER_OPEN.name(), BROWSER.name(), SCREENSHOT.name()].contains(&name)
}

/// Every published tool.
pub const PUBLISHED: [&Entry; 33] = [
    &HTTP_REQUEST,
    &WEB_FETCH,
    &NOTIFY,
    &WEB_SEARCH,
    &MEMORY_STORE,
    &MEMORY_RECALL,
    &MEMORY_LIST,
    &MEMORY_FORGET,
    &UPDATE_PLAN,
    &ASK_USER,
    &MESSAGE,
    &FLEET_STEER,
    &FLEET_ACTIVITY,
    &SCHEDULE,
    &TRIGGER_ADD,
    &TRIGGER_LIST,
    &TRIGGER_REMOVE,
    &OUTPUT_SET,
    &REQUEST_ACCESS,
    &TASK_START,
    &TASK_INPUT,
    &TASK_CONTROL,
    &RUN_COMMAND,
    &MANAGE_PROCESS,
    &GIT,
    &FILE_READ,
    &FILE_WRITE,
    &FILE_EDIT,
    &APPLY_PATCH,
    &IMAGE,
    &BROWSER,
    &BROWSER_OPEN,
    &SCREENSHOT,
];

/// The tools that start, steer, and control durable tasks: offered only to a
/// run whose payload carries a decision profile, the judge a task's runs are
/// assessed by.
pub const TASK_TOOLS: [&Entry; 3] = [&TASK_START, &TASK_INPUT, &TASK_CONTROL];

/// Whether `name` is one of [`TASK_TOOLS`].
#[must_use]
pub fn is_task_tool(name: &str) -> bool {
    TASK_TOOLS.iter().any(|entry| entry.name == name)
}

/// Every published tool a run builds over its own backends when it starts:
/// every tool of `guffbolt`'s this catalog publishes.
pub const BACKED: [&Entry; 23] = [
    &WEB_SEARCH,
    &HTTP_REQUEST,
    &WEB_FETCH,
    &NOTIFY,
    &MEMORY_STORE,
    &MEMORY_RECALL,
    &MEMORY_LIST,
    &MEMORY_FORGET,
    &UPDATE_PLAN,
    &ASK_USER,
    &MESSAGE,
    &SCHEDULE,
    &RUN_COMMAND,
    &MANAGE_PROCESS,
    &GIT,
    &FILE_READ,
    &FILE_WRITE,
    &FILE_EDIT,
    &APPLY_PATCH,
    &IMAGE,
    &BROWSER,
    &BROWSER_OPEN,
    &SCREENSHOT,
];

/// How many async subagent tools `guffbolt` builds over the daemon backend,
/// which a run names as it names a published tool.
pub const CHILDREN: usize = guffbolt::tools::subagents::SUBAGENT_TOOLS.len();

/// `guffbolt`'s async subagent tool named `name`, when it is one.
///
/// It runs over the run's daemon verbs, and this catalog publishes it under
/// `guffbolt`'s own name, never spelled here.
#[must_use]
pub fn children_tool(name: &str) -> Option<&'static str> {
    built_in(name)
        .filter(|tool| tool.needs == [Backend::Subagents])
        .map(|tool| tool.name)
}

/// Whether a run builds the tool named `name` over its own backends: a
/// [`BACKED`] entry, or one of `guffbolt`'s subagent tools.
#[must_use]
pub fn builds(name: &str) -> bool {
    BACKED.iter().any(|entry| entry.name == name) || children_tool(name).is_some()
}

/// The published entry named `name`, if any.
#[must_use]
pub fn published(name: &str) -> Option<&'static Entry> {
    PUBLISHED.into_iter().find(|entry| entry.name == name)
}

/// The handlers this runner hosts, and where a run's own notifier sends.
#[derive(Debug)]
pub struct Catalog {
    handlers: Vec<Box<CatalogTool>>,
    transport: Option<SharedTransport>,
}

impl Catalog {
    /// A catalog hosting `handlers`, whose runs send no notification. Where
    /// two serve one tool, the first is used.
    #[must_use]
    pub fn new(handlers: Vec<Box<CatalogTool>>) -> Self {
        Self {
            handlers,
            transport: None,
        }
    }

    /// A catalog hosting every handler this runner carries: the fleet tools
    /// over its verbs. Each run's web tools and notifier send through
    /// `transport`; every other tool is `guffbolt`'s, which the run builds.
    #[must_use]
    pub fn hosted(transport: Arc<dyn Transport>) -> Self {
        let mut hosted = Self::new(vec![
            Typed::boxed(FleetSteer),
            Typed::boxed(FleetActivity),
            Typed::boxed(TriggerAdd),
            Typed::boxed(TriggerList),
            Typed::boxed(TriggerRemove),
            Typed::boxed(OutputSet),
            Typed::boxed(RequestAccess),
            Typed::boxed(TaskStart),
            Typed::boxed(TaskInput),
            Typed::boxed(TaskControl),
        ]);
        hosted.transport = Some(transport);
        hosted
    }

    /// Where each run's web tools and notifier send; `None` for a catalog
    /// that sends none, whose requests are refused.
    #[must_use]
    pub fn transport(&self) -> Option<&dyn Transport> {
        self.transport.as_deref()
    }

    /// The tools a run naming `names` is offered: a handler this catalog
    /// hosts, else a tool the run builds over its own backends, else one of
    /// `guffbolt`'s subagent tools.
    ///
    /// # Errors
    /// The first name with none of these, or no published tool at all: the
    /// run is refused rather than run without it.
    pub fn select<S: AsRef<str>>(&self, names: &[S]) -> Result<Selection<'_>> {
        let mut selection = Selection::default();
        for name in names.iter().map(AsRef::as_ref) {
            if selection.offers(name) {
                continue;
            }
            let Some(entry) = published(name) else {
                if name == TOOL_SEARCH {
                    selection.tools.push(Offered::Built(TOOL_SEARCH));
                    continue;
                }
                let built = children_tool(name).ok_or_else(|| error::unhosted(name))?;
                selection.tools.push(Offered::Built(built));
                continue;
            };
            let offered = match self.handler(name) {
                Some(handler) => Offered::Handler(entry, handler),
                None if BACKED.contains(&entry) => Offered::Backed(entry),
                None => return Err(error::unhosted(name)),
            };
            selection.tools.push(offered);
        }
        Ok(selection)
    }

    fn handler(&self, name: &str) -> Option<&CatalogTool> {
        self.handlers
            .iter()
            .map(Box::as_ref)
            .find(|handler| handler.name() == name)
    }
}

#[cfg(test)]
mod tests;
