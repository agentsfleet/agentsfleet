//! Secret-kind and courtesy host checks for MCP server persistence.

use af_core::id::Uuid7;
use afd_vault::SecretName;

use crate::error::{Result, query, raise};

use super::store::McpServers;

impl McpServers {
    /// Checks that `name` exists with the expected vault `Kind` (`connection` for
    /// hosted MCP OAuth providers, `custom_secret` otherwise) and, as a courtesy
    /// check at save time, that a host-bound `custom_secret` matches the endpoint
    /// host. The runner's connect-time check is the authoritative fence.
    pub(super) async fn ensure_secret_exists(
        &self,
        workspace: &Uuid7,
        name: &SecretName,
        endpoint_url: &str,
    ) -> Result<()> {
        let expected_kind = if crate::Provider::parse(name.as_str())
            .and_then(crate::Provider::mcp_resource)
            .is_some()
        {
            afd_vault::Kind::Connection
        } else {
            afd_vault::Kind::CustomSecret
        };
        let mut conn = self.database.acquire().await?;
        let eligible: bool = sqlx::query_scalar(include_str!("sql/eligible_secret.sql"))
            .bind(workspace)
            .bind(name.as_str())
            .bind(expected_kind.as_str())
            .fetch_one(conn.as_mut())
            .await
            .map_err(query("check MCP credential kind"))?;
        if !eligible {
            return Err(raise::mcp_secret_not_found());
        }
        drop(conn);
        if expected_kind == afd_vault::Kind::CustomSecret {
            let described = self
                .vault
                .directory()
                .describe(workspace, &[name.as_str()])
                .await?;
            if let Some(secret_host) = described
                .get(name.as_str())
                .and_then(afd_vault::Descriptor::host)
            {
                let endpoint_host = af_secrets::canonical_host(endpoint_url);
                if endpoint_host.as_deref() != Some(secret_host) {
                    return Err(raise::mcp_invalid_input(
                        "This secret signs in to a different host than the MCP server URL",
                    ));
                }
            }
        }
        Ok(())
    }
}
