//! Built-in tool backend identifiers, and why a build refuses.

use std::fmt;

use super::catalog;

/// What a built-in tool calls to do its work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Backend {
    /// Where commands run and files live: [`crate::tools::Env`].
    Env,
    /// The browser the run can drive.
    Browser,
    /// The processes a run keeps open across calls: [`crate::tools::Sessions`].
    Sessions,
    /// Where requests leave for the network: [`crate::tools::Outbound`].
    Outbound,
    /// Where search and page extraction are routed.
    Search,
    /// Where memories are kept: [`crate::tools::MemoryStore`].
    Memory,
    /// Where jobs are kept and fired: [`crate::tools::Scheduler`].
    Scheduler,
    /// Where a line to the conversation goes: [`crate::tools::Channel`].
    Channel,
    /// Where a notification goes: [`crate::tools::Notifier`].
    Notifier,
    /// A run's in-process children: [`crate::agents::Agents`].
    Agents,
    /// Cross-turn asynchronous subagents: [`crate::tools::SubagentBackend`].
    Subagents,
}

impl Backend {
    /// Its name, as a refusal reads it.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Env => "env",
            Self::Browser => "browser",
            Self::Sessions => "sessions",
            Self::Outbound => "outbound",
            Self::Search => "search",
            Self::Memory => "memory",
            Self::Scheduler => "scheduler",
            Self::Channel => "channel",
            Self::Notifier => "notifier",
            Self::Agents => "agents",
            Self::Subagents => "subagents",
        }
    }
}

impl fmt::Display for Backend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// What building a run's tools answers.
pub type Result<T, E = BuildError> = core::result::Result<T, E>;

/// Why a run's tools were not built.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum BuildError {
    /// A tool the config names whose backend the builder was never given.
    MissingBackend(MissingBackend),
    /// Two tools added with [`with_tool`](super::ToolsBuilder::with_tool)
    /// have the name a config entry offers, so a call by it could reach only
    /// one of them: the name they share.
    DuplicateTool(String),
}

impl BuildError {
    /// The tool the build refused over: the one missing its backend, or the
    /// name two added tools share.
    #[must_use]
    pub fn tool(&self) -> &str {
        match self {
            Self::MissingBackend(missing) => missing.tool(),
            Self::DuplicateTool(name) => name,
        }
    }

    /// The backend a named tool was missing; `None` for a shared name.
    #[must_use]
    pub const fn backend(&self) -> Option<Backend> {
        match self {
            Self::MissingBackend(missing) => Some(missing.backend()),
            Self::DuplicateTool(_) => None,
        }
    }
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingBackend(missing) => missing.fmt(f),
            Self::DuplicateTool(name) => {
                write!(
                    f,
                    "{name} is the name of two added tools, and it can call only one"
                )
            }
        }
    }
}

impl std::error::Error for BuildError {}

impl From<MissingBackend> for BuildError {
    fn from(missing: MissingBackend) -> Self {
        Self::MissingBackend(missing)
    }
}

/// A tool the config names whose backend the builder was never given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissingBackend {
    pub(super) tool: String,
    pub(super) backend: Backend,
}

impl MissingBackend {
    /// The tool the config named.
    #[must_use]
    pub fn tool(&self) -> &str {
        &self.tool
    }

    /// The backend it needs.
    #[must_use]
    pub const fn backend(&self) -> Backend {
        self.backend
    }
}

impl fmt::Display for MissingBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{} needs a {} backend, and the builder was given none",
            self.tool, self.backend
        )
    }
}

impl std::error::Error for MissingBackend {}

/// A tool the builder builds itself, by name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BuiltIn {
    /// The name the model calls it by.
    pub name: &'static str,
    /// The backends it is built over; none for a tool that takes none.
    pub needs: &'static [Backend],
}

/// The built-in tool named `name`, when the builder builds one: what an
/// embedder that publishes its own list of tools asks before it refuses a
/// name it does not know.
#[must_use]
pub fn built_in(name: &str) -> Option<BuiltIn> {
    catalog::TOOLS
        .iter()
        .find(|tool| tool.name == name)
        .copied()
}
