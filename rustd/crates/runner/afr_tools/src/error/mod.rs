//! What the catalog refuses.
//!
//! One error type with `pub type Result<T, E = Error>` beside it, under the
//! `af_core::error_shell!` hull: the refusal carries the tool's name, so it
//! takes the boxed kind, the backtrace and the `[CODE]` rendering. Upstream
//! MCP client faults lift through `af_core::error_lifts!`.
//!
//! # Which code, and why none is new
//!
//! A refused run is read by an operator on the host's journal, never by a
//! tenant, so it reuses the registry's code for a fleet whose configuration
//! cannot run, the way the rest of the runner reuses codes
//! (`docs/RUST_ERROR_STANDARD.md`). The log line's `event` says which refusal.

use std::time::Duration;

use af_core::error_code::{self, ErrorCode};

af_core::error_shell!(
    /// A catalog refusal, with the backtrace of where it was raised.
    pub struct Error(ErrorKind);
);

/// Every way the catalog refuses.
#[derive(Debug, thiserror::Error)]
pub(crate) enum ErrorKind {
    /// The run's policy names a tool this runner cannot host.
    #[error("the policy names a tool this runner cannot host: {name}")]
    Unhosted {
        /// The tool's name, as the policy spells it.
        name: String,
    },

    /// The policy binds a repository whose name is not `owner/name`.
    #[error("the policy binds a repository this runner cannot check out: {name}")]
    InvalidRepository {
        /// The repository, as the policy spells it.
        name: String,
    },

    /// The policy binds two repositories that would land in one directory.
    #[error(
        "the policy binds two repositories this runner would check out in one directory: \
         {first} and {second}"
    )]
    SharedDirectory {
        /// The first of the two, as the policy spells it.
        first: String,
        /// The second.
        second: String,
    },

    /// Connecting to a workspace MCP server exceeded its startup deadline.
    #[error("timed out connecting to MCP server `{slug}` after {timeout:?}")]
    McpConnectTimeout {
        /// Configured MCP server slug.
        slug: String,
        /// Applied startup deadline.
        timeout: Duration,
    },

    /// Connecting to or discovering tools from a workspace MCP server failed.
    #[error("failed connecting to MCP server")]
    McpConnect {
        /// Underlying MCP client error.
        #[source]
        source: guffbolt::tools::mcp::McpError,
    },
}

af_core::error_lifts!(Error, ErrorKind:
    guffbolt::tools::mcp::McpError => McpConnect,
);

/// The one alias every signature in this crate spells.
pub type Result<T, E = Error> = std::result::Result<T, E>;

impl Error {
    /// The registry code this refusal is logged under.
    #[must_use]
    pub const fn code(&self) -> ErrorCode {
        match self.kind() {
            ErrorKind::Unhosted { .. }
            | ErrorKind::InvalidRepository { .. }
            | ErrorKind::SharedDirectory { .. } => error_code::AGENTSFLEET_INVALID_CONFIG,
            ErrorKind::McpConnectTimeout { .. } | ErrorKind::McpConnect { .. } => {
                error_code::INTERNAL_OPERATION_FAILED
            }
        }
    }

    /// The tool a refused run named, for its log line.
    #[must_use]
    pub fn unhosted_tool(&self) -> Option<&str> {
        match self.kind() {
            ErrorKind::Unhosted { name } => Some(name),
            ErrorKind::InvalidRepository { .. }
            | ErrorKind::SharedDirectory { .. }
            | ErrorKind::McpConnectTimeout { .. }
            | ErrorKind::McpConnect { .. } => None,
        }
    }

    /// Bounded low-cardinality failure class for `mcp_server_connect_failed` logs.
    #[must_use]
    pub fn mcp_error_class(&self) -> &'static str {
        match self.kind() {
            ErrorKind::McpConnectTimeout { .. } => "connect_timeout",
            ErrorKind::McpConnect { source } => source.error_class(),
            ErrorKind::Unhosted { .. }
            | ErrorKind::InvalidRepository { .. }
            | ErrorKind::SharedDirectory { .. } => "config",
        }
    }

    /// Which two of a server's tools share a name, when that is why its tools
    /// were refused: what an operator renames.
    #[must_use]
    pub fn mcp_shared_tools(&self) -> Option<(&str, &str)> {
        match self.kind() {
            ErrorKind::McpConnect {
                source: guffbolt::tools::mcp::McpError::SharedName { first, second, .. },
            } => Some((first, second)),
            _other => None,
        }
    }

    /// Upstream HTTP status code when an MCP connection error carried one.
    #[must_use]
    pub fn mcp_http_status(&self) -> Option<u16> {
        match self.kind() {
            ErrorKind::McpConnect { source } => source.http_status(),
            ErrorKind::McpConnectTimeout { .. }
            | ErrorKind::Unhosted { .. }
            | ErrorKind::InvalidRepository { .. }
            | ErrorKind::SharedDirectory { .. } => None,
        }
    }
}

/// A policy binding `name`, which is not a repository this runner can check
/// out.
pub(crate) fn invalid_repository(name: &str) -> Error {
    Error::from(ErrorKind::InvalidRepository {
        name: name.to_owned(),
    })
}

/// A policy binding `first` and `second`, which would land in one directory.
pub(crate) fn shared_directory(first: &str, second: &str) -> Error {
    Error::from(ErrorKind::SharedDirectory {
        first: first.to_owned(),
        second: second.to_owned(),
    })
}

/// A policy naming `name`, which this runner cannot host.
pub(crate) fn unhosted(name: &str) -> Error {
    Error::from(ErrorKind::Unhosted {
        name: name.to_owned(),
    })
}

/// Connecting to MCP server `slug` exceeded `timeout`.
pub(crate) fn mcp_connect_timeout(slug: &str, timeout: Duration) -> Error {
    Error::from(ErrorKind::McpConnectTimeout {
        slug: slug.to_owned(),
        timeout,
    })
}

#[cfg(test)]
mod tests;
