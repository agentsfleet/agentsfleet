//! `sqlx::FromRow` projections for `connector.mcp_servers`.

use af_core::id::Uuid7;
use jiff::Timestamp;

use super::model::{AuthKind, EnabledMcpServer, McpServerRecord};

#[derive(sqlx::FromRow)]
pub(super) struct ServerRow {
    id: Uuid7,
    workspace_id: Uuid7,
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

#[derive(sqlx::FromRow)]
pub(super) struct EnabledRow {
    manifest: Option<sqlx::types::Json<crate::registry::catalogue::Hosted>>,
    slug: String,
    display_name: String,
    endpoint_url: String,
    auth_kind: String,
    secret_name: Option<String>,
    auth_header: Option<String>,
}

impl ServerRow {
    pub(super) fn into_record(self) -> McpServerRecord {
        McpServerRecord {
            id: self.id,
            workspace_id: self.workspace_id,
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

impl EnabledRow {
    pub(super) fn into_enabled(self) -> Result<EnabledMcpServer, sqlx::Error> {
        let provider = match self.manifest {
            Some(profile) => Some(
                profile
                    .0
                    .intern(self.secret_name.as_deref())
                    .map_err(|error| sqlx::Error::Decode(Box::new(error)))?,
            ),
            None => self
                .secret_name
                .as_deref()
                .and_then(crate::Provider::parse)
                .filter(|p| p.hosted().is_some()),
        };
        Ok(EnabledMcpServer {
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
