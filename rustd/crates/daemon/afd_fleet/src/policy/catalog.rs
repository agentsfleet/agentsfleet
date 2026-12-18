//! The tools every run is offered: the runner's published catalog and its
//! sub-agent tools, spelled once for the daemon.
//!
//! The daemon never depends on the runner, so the names are spelled here, in
//! the runner's catalog order (`afr_tools/src/catalog/mod.rs`, `PUBLISHED`).
//! The runner refuses a run naming a tool it does not host, so a name that
//! drifts fails the run loudly rather than shrinking what it may call.

use std::borrow::Cow;

/// Every unconditionally published tool (excluding conditional `notify` and task tools).
pub const PUBLISHED: [&str; 28] = [
    "http_request",
    "web_fetch",
    "web_search",
    "memory_store",
    "memory_recall",
    "memory_list",
    "memory_forget",
    "update_plan",
    "ask_user",
    "message",
    "fleet_steer",
    "fleet_activity",
    "schedule",
    "trigger_add",
    "trigger_list",
    "trigger_remove",
    "request_access",
    "run_command",
    "manage_process",
    "git",
    "file_read",
    "file_write",
    "file_edit",
    "apply_patch",
    "image",
    "browser",
    "browser_open",
    "screenshot",
];

/// The async cross-turn subagent tools offered over `guffbolt::tools::SubagentBackend`.
pub const SUB_AGENTS: [&str; 4] = [
    "define_subagent",
    "invoke_subagent",
    "send_message",
    "manage_subagents",
];

/// The tools that start, steer, and control durable tasks: offered only to a
/// run that can be judged, because a task's runs end with the decision model
/// deciding whether it is done.
pub const TASK_TOOLS: [&str; 3] = ["task_start", "task_input", "task_control"];

/// Lazy tool discovery offered whenever a run carries enabled remote MCP servers.
pub const TOOL_SEARCH: &str = "tool_search";

/// Push notification tool offered only when the workspace connected Pushover
/// and the deployment configured `app-pushover`.
pub const NOTIFY: &str = "notify";

/// The tools a run is offered: every published tool and every sub-agent tool,
/// and the task tools when `judged`.
#[must_use]
pub fn offered<'a>(judged: bool) -> Vec<Cow<'a, str>> {
    offered_for(judged, false, false)
}

/// The tools a run is offered, appending [`TOOL_SEARCH`] when `has_mcp` is true
/// and [`NOTIFY`] when `notify_available` is true.
#[must_use]
pub fn offered_for<'a>(
    judged: bool,
    has_mcp: bool,
    notify_available: bool,
) -> Vec<Cow<'a, str>> {
    let tasks: &[&'static str] = if judged { &TASK_TOOLS } else { &[] };
    let search: &[&'static str] = if has_mcp { &[TOOL_SEARCH] } else { &[] };
    let notify: &[&'static str] = if notify_available { &[NOTIFY] } else { &[] };
    PUBLISHED
        .iter()
        .chain(notify)
        .chain(&SUB_AGENTS)
        .chain(tasks)
        .chain(search)
        .map(|&name| Cow::Borrowed(name))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{NOTIFY, PUBLISHED, SUB_AGENTS, TASK_TOOLS, offered, offered_for};

    #[test]
    fn a_judged_run_is_offered_every_tool_and_the_task_tools() {
        let tools = offered(true);
        assert_eq!(tools.len(), 35);
        for name in PUBLISHED.iter().chain(&SUB_AGENTS).chain(&TASK_TOOLS) {
            assert!(tools.iter().any(|tool| tool == name), "{name} is offered");
        }
        assert!(!tools.iter().any(|tool| tool == NOTIFY));
    }

    #[test]
    fn a_run_that_cannot_be_judged_is_offered_no_task_tool() {
        let tools = offered(false);
        assert_eq!(tools.len(), 32);
        for name in TASK_TOOLS {
            assert!(!tools.iter().any(|tool| tool == name), "{name} is withheld");
        }
        assert!(tools.iter().any(|tool| tool == "request_access"));
        assert!(tools.iter().any(|tool| tool == "invoke_subagent"));
        assert!(!tools.iter().any(|tool| tool == NOTIFY));
        let with_notify = offered_for(false, false, true);
        assert_eq!(with_notify.len(), 33);
        assert!(with_notify.iter().any(|tool| tool == NOTIFY));
    }

    #[test]
    fn no_tool_is_offered_twice() {
        let tools = offered(true);
        for (index, tool) in tools.iter().enumerate() {
            assert!(
                !tools.iter().take(index).any(|earlier| earlier == tool),
                "{tool} is offered twice"
            );
        }
    }
}
