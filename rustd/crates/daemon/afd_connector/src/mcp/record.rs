//! Persisted record, mutation input, and probe output types for organization MCP servers.

use std::fmt;

use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

use super::model::{AuthKind, McpEndpointUrl, McpSlug};

/// Persisted organization MCP server row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerRecord {
    /// Server primary key (`UUIDv7`).
    pub id: Uuid7,
    /// Owning organization (tenant) identifier.
    pub tenant_id: Uuid7,
    /// Organization-unique lowercase slug.
    pub slug: String,
    /// Human-readable display label.
    pub display_name: String,
    /// Remote `https://` endpoint URL.
    pub endpoint_url: String,
    /// Authentication mode (`none`, `bearer_secret`, `header_secret`).
    pub auth_kind: AuthKind,
    /// Internal `vault.tenant_secrets` key holding the auth credential (never returned on wire).
    pub secret_name: Option<String>,
    /// Custom HTTP header name (only when `auth_kind` is `header_secret`).
    pub auth_header: Option<String>,
    /// Whether this server is offered to fleets across the organization.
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

impl McpServerRecord {
    /// Whether this server currently holds a sealed organization credential.
    #[must_use]
    pub const fn has_token(&self) -> bool {
        self.secret_name.is_some()
    }
}

/// Minimal enabled-server projection used when building `ExecutionPolicy`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnabledMcpServer {
    /// The published app `secret_name` belongs to, read with the server.
    pub provider: Option<crate::Provider>,
    /// Organization-unique lowercase slug.
    pub slug: String,
    /// Human-readable display label.
    pub display_name: String,
    /// Remote `https://` endpoint URL.
    pub endpoint_url: String,
    /// Authentication mode (`none`, `bearer_secret`, `header_secret`).
    pub auth_kind: AuthKind,
    /// Internal `vault.tenant_secrets` key holding the auth credential.
    pub secret_name: Option<String>,
    /// Custom HTTP header name (only when `auth_kind` is `header_secret`).
    pub auth_header: Option<String>,
}

/// Validated input for creating an organization MCP server.
pub struct NewMcpServer {
    /// Organization-unique lowercase slug.
    pub slug: McpSlug,
    /// Human-readable display label.
    pub display_name: String,
    /// Validated public `https://` endpoint URL.
    pub endpoint_url: McpEndpointUrl,
    /// Authentication mode.
    pub auth_kind: AuthKind,
    /// Write-only inline token or header value (required for bearer/header auth).
    pub token: Option<SecretString>,
    /// Custom HTTP header name (required for `header_secret`).
    pub auth_header: Option<String>,
    /// Whether this server starts enabled.
    pub enabled: bool,
}

impl fmt::Debug for NewMcpServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewMcpServer")
            .field("slug", &self.slug)
            .field("display_name", &self.display_name)
            .field("endpoint_url", &self.endpoint_url)
            .field("auth_kind", &self.auth_kind)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("auth_header", &self.auth_header)
            .field("enabled", &self.enabled)
            .finish()
    }
}

/// Partial update for an existing organization MCP server.
#[derive(Default)]
pub struct McpServerPatch {
    /// Replacement display name when present.
    pub display_name: Option<String>,
    /// Replacement validated endpoint URL when present.
    pub endpoint_url: Option<McpEndpointUrl>,
    /// Replacement authentication mode when present.
    pub auth_kind: Option<AuthKind>,
    /// Optional replacement inline token (omitted/blank keeps saved token only when routing matches).
    pub token: Option<SecretString>,
    /// Replacement or cleared (`Some(None)`) custom auth header name.
    pub auth_header: Option<Option<String>>,
    /// Replacement enabled toggle when present.
    pub enabled: Option<bool>,
    /// Expected `resource_version` parsed from `If-Match`.
    pub expected_version: Option<i64>,
}

impl fmt::Debug for McpServerPatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("McpServerPatch")
            .field("display_name", &self.display_name)
            .field("endpoint_url", &self.endpoint_url)
            .field("auth_kind", &self.auth_kind)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .field("auth_header", &self.auth_header)
            .field("enabled", &self.enabled)
            .field("expected_version", &self.expected_version)
            .finish()
    }
}

/// One tool discovered by probing a remote MCP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProbedTool {
    /// Tool identifier advertised by the remote server.
    pub name: String,
    /// Human-readable tool description advertised by the remote server.
    pub description: String,
}

/// Result returned by probing an organization MCP server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeOutcome {
    /// Number of tools returned by `tools/list`.
    pub tool_count: usize,
    /// Advertised tools returned by `tools/list`.
    pub tools: Vec<ProbedTool>,
    /// Timestamp when the probe completed.
    pub probed_at: Timestamp,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_formats_redact_inline_tokens() {
        let secret = "tok_live_never_printed_in_debug";
        let Ok(slug) = McpSlug::parse("docs") else {
            return;
        };
        let Ok(endpoint_url) = McpEndpointUrl::parse("https://mcp.example.com/mcp") else {
            return;
        };
        let create = NewMcpServer {
            slug,
            display_name: "Docs".to_owned(),
            endpoint_url,
            auth_kind: AuthKind::BearerSecret,
            token: Some(SecretString::new(secret.to_owned())),
            auth_header: None,
            enabled: true,
        };
        let create_dbg = format!("{create:?}");
        assert!(create_dbg.contains("<redacted>"));
        assert!(!create_dbg.contains(secret));

        let patch = McpServerPatch {
            display_name: Some("Docs v2".to_owned()),
            endpoint_url: Some(create.endpoint_url),
            auth_kind: Some(AuthKind::HeaderSecret),
            token: Some(SecretString::new(secret.to_owned())),
            auth_header: Some(Some("X-API-Key".to_owned())),
            enabled: Some(false),
            expected_version: Some(2),
        };
        let patch_dbg = format!("{patch:?}");
        assert!(patch_dbg.contains("<redacted>"));
        assert!(!patch_dbg.contains(secret));
    }
}
