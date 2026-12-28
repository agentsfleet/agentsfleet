//! `sqlx::FromRow` projections for `app.mcp_servers`.

use af_core::id::Uuid7;
use jiff::Timestamp;
use serde_json::Value;

use super::model::{AuthKind, EnabledMcpServer, McpServerRecord};
use crate::registry::catalogue::App;

#[derive(sqlx::FromRow)]
pub(super) struct ServerRow {
    id: Uuid7,
    tenant_id: Uuid7,
    slug: String,
    display_name: String,
    endpoint_url: String,
    auth_kind: String,
    secret_name: Option<String>,
    auth_header: Option<String>,
    enabled: bool,
    cached_tool_count: i32,
    last_probed_at: Option<jiff_sqlx::Timestamp>,
    last_probe_error: Option<String>,
    resource_version: i64,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    created_at: Timestamp,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    updated_at: Timestamp,
}

/// Raw columns of one enabled `app.mcp_servers` row joined against `app.catalog`.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct EnabledMcpRow {
    /// The published app `secret_name` belongs to, if it is one.
    pub app: Option<Value>,
    /// Organization-unique lowercase slug (`app.mcp_servers.name`).
    pub slug: String,
    /// Human-readable display label.
    pub display_name: String,
    /// Remote `https://` endpoint URL.
    pub endpoint_url: String,
    /// Stored authentication mode (`none`, `bearer_secret`, `header_secret`).
    pub auth_kind: String,
    /// Internal `vault.tenant_secrets` key holding the auth credential.
    pub secret_name: Option<String>,
    /// Custom HTTP header name (only when `auth_kind` is `header_secret`).
    pub auth_header: Option<String>,
}

impl ServerRow {
    pub(super) fn into_record(self) -> McpServerRecord {
        McpServerRecord {
            id: self.id,
            tenant_id: self.tenant_id,
            slug: self.slug,
            display_name: self.display_name,
            endpoint_url: self.endpoint_url,
            auth_kind: AuthKind::parse(&self.auth_kind).unwrap_or(AuthKind::None),
            secret_name: self.secret_name,
            auth_header: self.auth_header,
            enabled: self.enabled,
            cached_tool_count: self.cached_tool_count,
            last_probed_at: self.last_probed_at.map(jiff_sqlx::Timestamp::to_jiff),
            last_probe_error: self.last_probe_error,
            resource_version: self.resource_version,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

impl EnabledMcpRow {
    /// The server, or nothing when it belongs to an app this daemon cannot use:
    /// where its credential may be sent is then unknown.
    #[must_use]
    pub fn into_enabled(self) -> Option<EnabledMcpServer> {
        let provider = match self.secret_name.as_deref().zip(self.app) {
            Some((id, manifest)) => Some(App::from_row(id, manifest)?.provider()),
            None => None,
        };
        Some(EnabledMcpServer {
            provider,
            slug: self.slug,
            display_name: self.display_name,
            endpoint_url: self.endpoint_url,
            auth_kind: AuthKind::parse(&self.auth_kind).unwrap_or(AuthKind::None),
            secret_name: self.secret_name,
            auth_header: self.auth_header,
        })
    }
}

#[cfg(test)]
#[path = "row_tests.rs"]
mod tests;
