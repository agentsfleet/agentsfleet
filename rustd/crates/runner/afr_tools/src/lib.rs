//! The tool catalog: every tool the published tools page names, the runtime
//! each executes in, and the handlers this runner hosts.
//!
//! The runner is the harness: a run's
//! `ExecutionPolicy.tools` selects which tools the model is offered, the model
//! picks by function calling, and the router in `afr_agent` runs each handler
//! where its [`Runtime`] says (`docs/architecture/runner_execution.md` §"Tool
//! catalog"). The generic tools are `guffbolt`'s, each built per run over
//! its backend ([`Backends`]): the run's sandbox ([`LazySandboxEnv`]), its
//! egress guard, its memory, its verbs ([`Fenced`]), and its
//! children, whose subagent tools this catalog publishes under `guffbolt`'s
//! own names.

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

/// How long a stopped engine may close calls and return measured work.
///
/// 5 s is Indy's number (Nov 24, 2026); no provider or transport forces one. It sits
/// inside the runner's expiry margin, which a compile-time assertion keeps within the
/// renewal window.
// limit: TL08
pub const ENGINE_STOP_GRACE: std::time::Duration = std::time::Duration::from_secs(5);

mod backed;
pub mod catalog;
pub mod error;
pub mod sandbox;
mod selection;
#[cfg(any(test, feature = "test-util"))]
pub mod stub;

mod egress;
mod generic;
mod handler;
#[cfg(test)]
mod http_request;
#[cfg(test)]
mod memory;
#[cfg(test)]
mod plan;
mod run;
mod runtime;
#[cfg(test)]
mod testing;
pub mod verbs;
#[cfg(test)]
mod web_fetch;

pub use self::backed::{
    Backends, HTTP_MCP_TRANSPORT, HttpMcpTransport, LazyMcp, MCP_CONNECT_TIMEOUT,
    MCP_DISCOVERY_CACHE_MAX_ENTRIES, MCP_DISCOVERY_CACHE_TTL, MCP_RATE_LIMIT_BASE_COOLDOWN,
    MCP_RATE_LIMIT_MAX_COOLDOWN, McpConnectFuture, McpDiscoveryCache, McpTransport, RunTools,
    is_mcp_tool_name, mcp_tool_slug,
};
pub use self::catalog::{Catalog, Entry};
pub use self::egress::{BrowserHost, check_browser_request};
pub use self::error::{Error, Result};
pub use self::generic::{LazySandboxEnv, RunMemory, SandboxEnv};
pub use self::run::{CallNumbers, Run};
pub use self::runtime::{CatalogTool, RunTool, Runtime, ToolContext, ToolErrorCode};
pub use self::selection::{Offered, Selection};
#[cfg(any(test, feature = "test-util"))]
pub use self::verbs::{CLOSED, Closed};
pub use self::verbs::{
    Fenced, FleetsCall, RunVerbs, ScheduleCall, SubagentCall, Unanswered, WebUnanswered,
};
