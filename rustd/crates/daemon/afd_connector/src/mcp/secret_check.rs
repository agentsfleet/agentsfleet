//! Secret-kind and courtesy host checks for MCP server persistence.

use af_core::id::Uuid7;
use afd_vault::{Kind, SecretName};

use crate::error::{Result, query, raise};

use super::store::McpServers;

const DETAIL_HOST_MISMATCH: &str =
    "This secret signs in to a different host than the MCP server URL";

#[derive(sqlx::FromRow)]
struct EligibleSecretRow {
    meta_host: Option<String>,
}

impl McpServers {
    /// Checks that `name` exists with the expected vault `Kind` (`connection` for
    /// hosted MCP OAuth providers, `custom_secret` otherwise) and, as a courtesy
    /// check at save time, that a host-bound `custom_secret` matches the endpoint
    /// host. The runner's connect-time check is the authoritative fence.
    ///
    /// Returns the expected vault kind and any hosted provider for refresh.
    pub(super) async fn ensure_secret_exists(
        &self,
        workspace: &Uuid7,
        name: &SecretName,
        endpoint_url: &str,
        kind: super::AuthKind,
    ) -> Result<(Kind, Option<crate::Provider>)> {
        let provider = self.resolve(name.as_str()).await?;
        super::hosted::check_resolved(provider, name.as_str(), endpoint_url, kind)?;
        let hosted = provider.filter(|p| p.mcp_resource().is_some());
        let expected_kind = if hosted.is_some() {
            Kind::Connection
        } else {
            Kind::CustomSecret
        };
        let mut conn = self.database.acquire().await?;
        let row: Option<EligibleSecretRow> =
            sqlx::query_as(include_str!("sql/eligible_secret.sql"))
                .bind(workspace)
                .bind(name.as_str())
                .bind(expected_kind.as_str())
                .fetch_optional(conn.as_mut())
                .await
                .map_err(query("check MCP credential kind"))?;
        let Some(row) = row else {
            return Err(raise::mcp_secret_not_found());
        };
        if expected_kind == Kind::CustomSecret
            && let Some(secret_host) = row.meta_host.as_deref()
        {
            let endpoint_host = af_secrets::canonical_host(endpoint_url);
            if endpoint_host.as_deref() != Some(secret_host) {
                return Err(raise::mcp_invalid_input(DETAIL_HOST_MISMATCH));
            }
        }
        Ok((expected_kind, hosted))
    }
}
