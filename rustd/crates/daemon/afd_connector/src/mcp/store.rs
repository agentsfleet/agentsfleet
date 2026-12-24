//! Postgres CRUD service for workspace remote MCP servers.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_db::Db;
use afd_vault::{SecretName, Vault};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;

use super::model::{
    EnabledMcpServer, McpServerPatch, McpServerRecord, NewMcpServer, validate_auth_parts,
    validate_display_name,
};
use super::probe::{DEFAULT_PROBE_TIMEOUT, HttpMcpProbe, McpProbe};
use super::row::{EnabledRow, ServerRow};
use crate::Provider;
use crate::error::{Result, query, raise};

const LIST_SERVERS: &str = include_str!("sql/list_servers.sql");
const LIST_ENABLED_SERVERS: &str = include_str!("sql/list_enabled_servers.sql");
const GET_SERVER: &str = include_str!("sql/get_server.sql");
const INSERT_SERVER: &str = include_str!("sql/insert_server.sql");
const UPDATE_SERVER: &str = include_str!("sql/update_server.sql");
const DELETE_SERVER: &str = include_str!("sql/delete_server.sql");

/// Postgres SQLSTATE `23505` (`unique_violation`).
const SQLSTATE_UNIQUE_VIOLATION: &str = "23505";

/// Workspace MCP server directory, CRUD writer, and live prober.
#[derive(Debug, Clone)]
pub struct McpServers {
    pub(crate) database: Db,
    pub(super) vault: Vault,
    entropy: Entropy,
    pub(super) probe: Arc<dyn McpProbe>,
    pub(super) hosted: Option<super::refresh::HostedRefresh>,
}

impl McpServers {
    /// Production store using [`HttpMcpProbe`] with DNS SSRF blocking.
    #[must_use]
    pub fn new(database: Db, vault: Vault, entropy: Entropy, client: reqwest::Client) -> Self {
        Self {
            database,
            vault,
            entropy,
            hosted: None,
            probe: Arc::new(HttpMcpProbe::new(client, DEFAULT_PROBE_TIMEOUT)),
        }
    }

    /// Store backed by a custom [`McpProbe`] (e.g., loopback mock server in tests).
    #[must_use]
    pub fn with_probe(
        database: Db,
        vault: Vault,
        entropy: Entropy,
        probe: Arc<dyn McpProbe>,
    ) -> Self {
        Self {
            database,
            vault,
            entropy,
            probe,
            hosted: None,
        }
    }

    /// Lists all MCP servers configured in `workspace`.
    ///
    /// # Errors
    /// Reports datastore unavailability or query failure.
    pub async fn list(&self, workspace: &Uuid7) -> Result<Vec<McpServerRecord>> {
        let mut conn = self.database.acquire().await?;
        let rows: Vec<ServerRow> = sqlx::query_as(LIST_SERVERS)
            .bind(workspace)
            .fetch_all(conn.as_mut())
            .await
            .map_err(query("list workspace mcp servers"))?;
        Ok(rows.into_iter().map(ServerRow::into_record).collect())
    }

    pub(crate) fn with_hosted_oauth(
        mut self,
        admin: Option<Uuid7>,
        client: reqwest::Client,
        endpoint_override: Option<&str>,
    ) -> Self {
        self.hosted = admin.map(|admin| super::refresh::HostedRefresh {
            admin,
            client,
            endpoint_override: endpoint_override.map(str::to_owned),
        });
        self
    }

    /// Lists only `enabled = TRUE` MCP servers for run policy assembly,
    /// refreshing any expired hosted OAuth grant after releasing the pool
    /// connection.
    ///
    /// # Errors
    /// Reports datastore unavailability or query failure.
    pub async fn list_enabled(&self, workspace: &Uuid7) -> Result<Vec<EnabledMcpServer>> {
        let servers = {
            let mut conn = self.database.acquire().await?;
            Self::list_enabled_on(conn.as_mut(), workspace)
                .await
                .map_err(query("list enabled workspace mcp servers"))?
        };
        Ok(self.prepare_enabled(workspace, servers).await)
    }

    /// Check bound destinations and refresh hosted credentials after releasing the DB connection.
    pub async fn prepare_enabled(
        &self,
        workspace: &Uuid7,
        servers: Vec<EnabledMcpServer>,
    ) -> Vec<EnabledMcpServer> {
        let mut ready = Vec::with_capacity(servers.len());
        let now = af_core::clock::now();
        for server in servers {
            if let Some(name) = server.secret_name.as_deref()
                && super::hosted::check_destination(
                    server.provider,
                    name,
                    &server.endpoint_url,
                    server.auth_kind,
                )
                .is_err()
            {
                continue;
            }
            if let Some(provider) = server.provider
                && let Err(failure) = self.refresh_hosted(workspace, provider, now).await
            {
                let (error_code, slug, event) = (
                    failure.code().as_str(),
                    server.slug.as_str(),
                    "mcp_server_connect_failed",
                );
                tracing::warn!(error_code, slug, event);
                continue;
            }
            ready.push(server);
        }
        ready
    }

    /// Reads enabled MCP servers on an existing Postgres connection (used inside run assembly).
    ///
    /// # Errors
    /// Propagates the underlying `sqlx::Error`.
    pub async fn list_enabled_on(
        conn: &mut sqlx::PgConnection,
        workspace: &Uuid7,
    ) -> std::result::Result<Vec<EnabledMcpServer>, sqlx::Error> {
        let rows: Vec<EnabledRow> = sqlx::query_as(LIST_ENABLED_SERVERS)
            .bind(workspace)
            .bind(afd_vault::Kind::CustomSecret.as_str())
            .bind(afd_vault::Kind::Connection.as_str())
            .fetch_all(conn)
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(EnabledRow::into_enabled)
            .collect())
    }

    /// Reads one MCP server in `workspace`, returning `UZ-MCP-001` if absent.
    ///
    /// # Errors
    /// Returns `UZ-MCP-001` when missing, or datastore/query failure.
    pub async fn get(&self, workspace: &Uuid7, id: &Uuid7) -> Result<McpServerRecord> {
        let mut conn = self.database.acquire().await?;
        let row: Option<ServerRow> = sqlx::query_as(GET_SERVER)
            .bind(id)
            .bind(workspace)
            .fetch_optional(conn.as_mut())
            .await
            .map_err(query("read workspace mcp server"))?;
        row.map(ServerRow::into_record)
            .ok_or_else(raise::mcp_server_not_found)
    }

    /// Registers a new remote HTTPS MCP server in `workspace`.
    ///
    /// Verifies any referenced vault secret exists before inserting.
    ///
    /// # Errors
    /// Returns `UZ-MCP-004` if `secret_name` does not exist, `UZ-MCP-002` on
    /// a slug already taken or held for a published app, or datastore/query
    /// errors.
    pub async fn create(
        &self,
        workspace: &Uuid7,
        new: NewMcpServer,
        now: Timestamp,
    ) -> Result<McpServerRecord> {
        // Signing in to a hosted app writes a server under the app's id, so one
        // already there would make that sign-in fail after the person consented.
        let app = self.resolve(new.slug.as_str()).await?;
        if app.and_then(Provider::mcp_resource).is_some() {
            return Err(raise::mcp_slug_taken());
        }
        if let Some(secret) = new.secret_name.as_ref() {
            self.ensure_secret_exists(workspace, secret, new.endpoint_url.as_str(), new.auth_kind)
                .await?;
        }
        let id = self.entropy.uuid7(now)?;
        let mut conn = self.database.acquire().await?;
        let inserted: Result<ServerRow, sqlx::Error> = sqlx::query_as(INSERT_SERVER)
            .bind(&id)
            .bind(workspace)
            .bind(new.slug.as_str())
            .bind(&new.display_name)
            .bind(new.endpoint_url.as_str())
            .bind(new.auth_kind.as_str())
            .bind(new.secret_name.as_ref().map(SecretName::as_str))
            .bind(new.auth_header.as_deref())
            .bind(new.enabled)
            .bind(now.to_sqlx())
            .fetch_one(conn.as_mut())
            .await;
        match inserted {
            Ok(row) => Ok(row.into_record()),
            Err(err) if is_unique_violation(&err) => Err(raise::mcp_slug_taken()),
            Err(err) => Err(query("insert workspace mcp server")(err)),
        }
    }

    /// Updates an existing MCP server with optional optimistic concurrency (`If-Match`).
    ///
    /// # Errors
    /// Returns `UZ-MCP-001` if absent, `UZ-FLEET-003` (412) if `expected_version`
    /// is stale, `UZ-MCP-004` if a newly referenced secret is absent, or validation errors.
    pub async fn update(
        &self,
        workspace: &Uuid7,
        id: &Uuid7,
        patch: McpServerPatch,
        now: Timestamp,
    ) -> Result<McpServerRecord> {
        let current = self.get(workspace, id).await?;
        if patch
            .expected_version
            .is_some_and(|expected| expected != current.resource_version)
        {
            return Err(raise::mcp_version_conflict());
        }
        let managed = current.secret_name.as_deref() == Some(current.slug.as_str())
            && self
                .resolve(&current.slug)
                .await?
                .and_then(Provider::mcp_resource)
                == Some(current.endpoint_url.as_str());
        let display_name = match patch.display_name {
            Some(name) => validate_display_name(&name)?,
            None => current.display_name,
        };
        let endpoint_url = match patch.endpoint_url {
            Some(url) => url.as_str().to_owned(),
            None => current.endpoint_url,
        };
        let auth_kind = patch.auth_kind.unwrap_or(current.auth_kind);
        let raw_secret = match patch.secret_name {
            Some(value) => value,
            None => current.secret_name,
        };
        let raw_header = match patch.auth_header {
            Some(value) => value,
            None => current.auth_header,
        };
        let (secret_name, auth_header) =
            validate_auth_parts(auth_kind, raw_secret.as_deref(), raw_header.as_deref())?;
        if let Some(secret) = secret_name.as_ref() {
            self.ensure_secret_exists(workspace, secret, &endpoint_url, auth_kind)
                .await?;
        }
        if managed && secret_name.as_ref().map(SecretName::as_str) != Some(current.slug.as_str()) {
            return Err(super::hosted::managed_error());
        }
        let enabled = patch.enabled.unwrap_or(current.enabled);
        let mut conn = self.database.acquire().await?;
        let updated: Option<ServerRow> = sqlx::query_as(UPDATE_SERVER)
            .bind(id)
            .bind(workspace)
            .bind(&display_name)
            .bind(&endpoint_url)
            .bind(auth_kind.as_str())
            .bind(secret_name.as_ref().map(SecretName::as_str))
            .bind(auth_header.as_deref())
            .bind(enabled)
            .bind(now.to_sqlx())
            .bind(patch.expected_version)
            .fetch_optional(conn.as_mut())
            .await
            .map_err(query("update workspace mcp server"))?;
        match updated {
            Some(row) => Ok(row.into_record()),
            None if patch.expected_version.is_some() => Err(raise::mcp_version_conflict()),
            None => Err(raise::mcp_server_not_found()),
        }
    }

    /// Deletes an MCP server by id. Returns `true` if a row was removed.
    ///
    /// # Errors
    /// Reports datastore unavailability or query failure.
    pub async fn delete(&self, workspace: &Uuid7, id: &Uuid7) -> Result<bool> {
        let mut tx = sqlx::Transaction::begin(self.database.acquire().await?, None)
            .await
            .map_err(query("begin MCP removal"))?;
        let removed: Option<(String, Option<String>, String)> = sqlx::query_as(DELETE_SERVER)
            .bind(id)
            .bind(workspace)
            .fetch_optional(&mut *tx)
            .await
            .map_err(query("delete workspace mcp server"))?;
        if let Some((slug, secret, endpoint)) = &removed
            && secret.as_ref() == Some(slug)
            && Provider::resolve_on(&mut tx, slug)
                .await
                .map_err(query("read the app behind an MCP server"))?
                .and_then(Provider::mcp_resource)
                == Some(endpoint.as_str())
        {
            return Err(super::hosted::managed_error());
        }
        tx.commit().await.map_err(query("commit MCP removal"))?;
        Ok(removed.is_some())
    }
}

fn is_unique_violation(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .and_then(sqlx::error::DatabaseError::code)
        .is_some_and(|code| code == SQLSTATE_UNIQUE_VIOLATION)
}
