//! Folded single-query reader for non-secret run-delivery metadata.
//!
//! Reads per-fleet restrictions, configured checkout repositories, enabled
//! organization MCP servers, workspace secret projections, and (when sharing
//! the run pool) organization connection names in one read-only `UNION ALL`
//! statement over a single MVCC snapshot. Zero ciphertext or envelope columns
//! are projected.

use af_core::id::Uuid7;
use afd_app::mcp::{EnabledMcpRow, EnabledMcpServer};
use afd_vault::Kind;
use serde_json::Value;
use sqlx::PgConnection;

use super::select::WorkspaceSecret;
use crate::error::{Result, query};
use crate::policy::access::{CheckoutRepo, CheckoutRepositories, Restrictions};

const CONTEXT_METADATA: &str = "prepare delivery metadata";
const PREPARE_DELIVERY_METADATA: &str = include_str!("sql/prepare_delivery_metadata.sql");

const ROW_KIND_RESTRICTION: &str = "restriction";
const ROW_KIND_REPOSITORY: &str = "repository";
const ROW_KIND_MCP_SERVER: &str = "mcp_server";
const ROW_KIND_WORKSPACE_SECRET: &str = "workspace_secret";
const ROW_KIND_TENANT_CONNECTION: &str = "tenant_connection";

/// Non-secret metadata assembled for one run delivery before OAuth preparation
/// or secret envelope opening.
#[derive(Default)]
pub(super) struct DeliveryMetadata {
    pub(super) restrictions: Restrictions,
    pub(super) checkout_repos: CheckoutRepositories,
    pub(super) enabled_mcp: Vec<EnabledMcpServer>,
    pub(super) vault_entries: Vec<WorkspaceSecret>,
    pub(super) org_connections: Vec<String>,
}

#[derive(sqlx::FromRow)]
struct DeliveryMetadataRow {
    row_kind: String,
    resource_namespace: Option<String>,
    resource_name: Option<String>,
    provider: Option<String>,
    repository: Option<String>,
    base_branch: Option<String>,
    slug: Option<String>,
    display_name: Option<String>,
    endpoint_url: Option<String>,
    auth_kind: Option<String>,
    secret_name: Option<String>,
    auth_header: Option<String>,
    app: Option<Value>,
    key_name: Option<String>,
    meta_kind: Option<String>,
    meta_host: Option<String>,
}

/// Reads delivery metadata in one round-trip on the caller's connection.
///
/// When `include_tenant_connections` is `false` (distinct vault pool), the
/// `vault.tenant_secrets` branch is skipped so the caller can read organization
/// connection names through its own `Vault` after releasing `connection`.
pub(super) async fn read_on(
    connection: &mut PgConnection,
    fleet_id: &Uuid7,
    tenant_id: &Uuid7,
    workspace_id: &Uuid7,
    include_tenant_connections: bool,
) -> Result<DeliveryMetadata> {
    let rows: Vec<DeliveryMetadataRow> = sqlx::query_as(PREPARE_DELIVERY_METADATA)
        .bind(fleet_id)
        .bind(tenant_id)
        .bind(workspace_id)
        .bind(Kind::McpToken.as_str())
        .bind(Kind::Connection.as_str())
        .bind(include_tenant_connections)
        .bind(ROW_KIND_RESTRICTION)
        .bind(ROW_KIND_REPOSITORY)
        .bind(ROW_KIND_MCP_SERVER)
        .bind(ROW_KIND_WORKSPACE_SECRET)
        .bind(ROW_KIND_TENANT_CONNECTION)
        .fetch_all(connection)
        .await
        .map_err(query(CONTEXT_METADATA))?;
    Ok(decode_rows(rows))
}

fn decode_rows(rows: Vec<DeliveryMetadataRow>) -> DeliveryMetadata {
    let mut metadata = DeliveryMetadata::default();
    for row in rows {
        match row.row_kind.as_str() {
            ROW_KIND_RESTRICTION => {
                if let (Some(namespace), Some(name)) = (row.resource_namespace, row.resource_name) {
                    metadata.restrictions.insert(&namespace, name);
                }
            }
            ROW_KIND_REPOSITORY => {
                if let (Some(provider), Some(repository)) = (row.provider, row.repository) {
                    metadata.checkout_repos.push(CheckoutRepo {
                        provider,
                        repository,
                        base_branch: row.base_branch,
                    });
                }
            }
            ROW_KIND_MCP_SERVER => {
                if let (Some(slug), Some(display_name), Some(endpoint_url), Some(auth_kind)) =
                    (row.slug, row.display_name, row.endpoint_url, row.auth_kind)
                {
                    let server = EnabledMcpRow {
                        app: row.app,
                        slug,
                        display_name,
                        endpoint_url,
                        auth_kind,
                        secret_name: row.secret_name,
                        auth_header: row.auth_header,
                    };
                    if let Some(enabled) = server.into_enabled() {
                        metadata.enabled_mcp.push(enabled);
                    }
                }
            }
            ROW_KIND_WORKSPACE_SECRET => {
                if let Some(key_name) = row.key_name {
                    metadata
                        .vault_entries
                        .push(WorkspaceSecret::from_projection(
                            key_name,
                            row.meta_kind.as_deref(),
                            row.meta_host,
                        ));
                }
            }
            ROW_KIND_TENANT_CONNECTION => {
                if let Some(key_name) = row.key_name {
                    metadata.org_connections.push(key_name);
                }
            }
            _ => {}
        }
    }
    metadata
}

#[cfg(test)]
#[path = "metadata_tests.rs"]
mod tests;
