//! Persisted record, mutation input, and probe output types for workspace MCP servers.

use af_core::id::Uuid7;
use afd_vault::SecretName;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::model::{AuthKind, McpEndpointUrl, McpSlug};

/// Persisted workspace MCP server row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerRecord {
    /// Server primary key (`UUIDv7`).
    pub id: Uuid7,
    /// Owning workspace identifier.
    pub workspace_id: Uuid7,
    /// Workspace-unique lowercase slug.
    pub slug: String,
    /// Human-readable display label.
    pub display_name: String,
    /// Remote `https://` endpoint URL.
    pub endpoint_url: String,
    /// Authentication mode (`none`, `bearer_secret`, `header_secret`).
    pub auth_kind: AuthKind,
    /// Vault secret name holding the auth token (when authenticated).
    pub secret_name: Option<String>,
    /// Custom HTTP header name (only when `auth_kind` is `header_secret`).
    pub auth_header: Option<String>,
    /// Whether this server is offered to workspace fleets.
    pub enabled: bool,
    /// Number of tools observed by the latest successful probe.
    pub cached_tool_count: i32,
    /// Timestamp of the latest probe attempt (succeeded or failed).
    pub last_probed_at: Option<Timestamp>,
    /// Sanitized error summary from the latest failed probe, or `None` after success.
    pub last_probe_error: Option<String>,
    /// Monotonic optimistic-concurrency version used for `ETag` / `If-Match`.
    pub resource_version: i64,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Last modification timestamp.
    pub updated_at: Timestamp,
}

/// Minimal enabled-server projection used when building `ExecutionPolicy`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnabledMcpServer {
    /// The published app `secret_name` belongs to, read with the server.
    pub provider: Option<crate::Provider>,
    /// Workspace-unique lowercase slug.
    pub slug: String,
    /// Human-readable display label.
    pub display_name: String,
    /// Remote `https://` endpoint URL.
    pub endpoint_url: String,
    /// Authentication mode (`none`, `bearer_secret`, `header_secret`).
    pub auth_kind: AuthKind,
    /// Vault secret name holding the auth token (when authenticated).
    pub secret_name: Option<String>,
    /// Custom HTTP header name (only when `auth_kind` is `header_secret`).
    pub auth_header: Option<String>,
}

/// Validated input for creating a workspace MCP server.
#[derive(Debug, Clone)]
pub struct NewMcpServer {
    /// Workspace-unique lowercase slug.
    pub slug: McpSlug,
    /// Human-readable display label.
    pub display_name: String,
    /// Validated public `https://` endpoint URL.
    pub endpoint_url: McpEndpointUrl,
    /// Authentication mode.
    pub auth_kind: AuthKind,
    /// Vault secret name (required for bearer/header auth).
    pub secret_name: Option<SecretName>,
    /// Custom HTTP header name (required for `header_secret`).
    pub auth_header: Option<String>,
    /// Whether this server starts enabled.
    pub enabled: bool,
}

/// Partial update for an existing workspace MCP server.
#[derive(Debug, Clone, Default)]
pub struct McpServerPatch {
    /// Replacement display name when present.
    pub display_name: Option<String>,
    /// Replacement validated endpoint URL when present.
    pub endpoint_url: Option<McpEndpointUrl>,
    /// Replacement authentication mode when present.
    pub auth_kind: Option<AuthKind>,
    /// Replacement or cleared (`Some(None)`) vault secret name.
    pub secret_name: Option<Option<String>>,
    /// Replacement or cleared (`Some(None)`) custom auth header name.
    pub auth_header: Option<Option<String>>,
    /// Replacement enabled toggle when present.
    pub enabled: Option<bool>,
    /// Expected `resource_version` parsed from `If-Match`.
    pub expected_version: Option<i64>,
}

/// One tool discovered by probing a remote MCP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbedTool {
    /// Tool identifier advertised by the remote server.
    pub name: String,
    /// Human-readable tool description advertised by the remote server.
    pub description: String,
}

/// Result returned by probing a workspace MCP server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOutcome {
    /// Number of tools returned by `tools/list`.
    pub tool_count: usize,
    /// Advertised tools returned by `tools/list`.
    pub tools: Vec<ProbedTool>,
    /// Timestamp when the probe completed.
    pub probed_at: Timestamp,
}
