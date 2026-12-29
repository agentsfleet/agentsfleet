//! Postgres CRUD service for organization remote MCP servers.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_db::Db;
use afd_vault::Vault;
use afd_vault::tenant::{MCP_TOKEN_KEY_PREFIX, mcp_token_key};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;

use super::model::{
    AuthKind, EnabledMcpServer, McpServerRecord, NewMcpServer, validate_create_auth,
};
use super::probe::{DEFAULT_PROBE_TIMEOUT, HttpMcpProbe, McpProbe};
use super::row::{EnabledMcpRow, ServerRow};
use crate::Provider;
use crate::error::{Result, query, raise};

const LIST_SERVERS: &str = include_str!("sql/list_servers.sql");
const LIST_ENABLED_SERVERS: &str = include_str!("sql/list_enabled_servers.sql");
const GET_SERVER: &str = include_str!("sql/get_server.sql");
pub(super) const LOCK_SERVER: &str = include_str!("sql/lock_server.sql");
const INSERT_SERVER: &str = include_str!("sql/insert_server.sql");
const DELETE_SERVER: &str = include_str!("sql/delete_server.sql");

/// Postgres SQLSTATE `23505` (`unique_violation`).
const SQLSTATE_UNIQUE_VIOLATION: &str = "23505";

/// Organization MCP server directory, CRUD writer, and live prober.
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

    /// Lists all MCP servers configured for `tenant`.
    ///
    /// # Errors
    /// Reports datastore unavailability or query failure.
    pub async fn list(&self, tenant: &Uuid7) -> Result<Vec<McpServerRecord>> {
        let mut conn = self.database.acquire().await?;
        Self::list_on(conn.as_mut(), tenant).await
    }

    /// As [`Self::list`], on a caller-held connection.
    ///
    /// # Errors
    /// Reports datastore unavailability or query failure.
    pub(crate) async fn list_on(
        conn: &mut sqlx::PgConnection,
        tenant: &Uuid7,
    ) -> Result<Vec<McpServerRecord>> {
        let rows: Vec<ServerRow> = sqlx::query_as(LIST_SERVERS)
            .bind(tenant)
            .fetch_all(conn)
            .await
            .map_err(query("list organization mcp servers"))?;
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
    pub async fn list_enabled(&self, tenant: &Uuid7) -> Result<Vec<EnabledMcpServer>> {
        let servers = {
            let mut conn = self.database.acquire().await?;
            Self::list_enabled_on(conn.as_mut(), tenant)
                .await
                .map_err(query("list enabled organization mcp servers"))?
        };
        Ok(self.prepare_enabled(tenant, servers).await)
    }

    /// Check bound destinations and refresh hosted credentials after releasing the DB connection.
    pub async fn prepare_enabled(
        &self,
        tenant: &Uuid7,
        servers: Vec<EnabledMcpServer>,
    ) -> Vec<EnabledMcpServer> {
        let mut ready = Vec::with_capacity(servers.len());
        let now = af_core::clock::now();
        for server in servers {
            if let Some(name) = server.secret_name.as_deref()
                && !name.starts_with(MCP_TOKEN_KEY_PREFIX)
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
                && let Err(failure) = self.refresh_hosted(tenant, provider, now).await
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
        tenant: &Uuid7,
    ) -> std::result::Result<Vec<EnabledMcpServer>, sqlx::Error> {
        let rows: Vec<EnabledMcpRow> = sqlx::query_as(LIST_ENABLED_SERVERS)
            .bind(tenant)
            .bind(afd_vault::Kind::McpToken.as_str())
            .bind(afd_vault::Kind::Connection.as_str())
            .fetch_all(conn)
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(EnabledMcpRow::into_enabled)
            .collect())
    }

    /// Reads one MCP server in `tenant`, returning `UZ-MCP-001` if absent.
    ///
    /// # Errors
    /// Returns `UZ-MCP-001` when missing, or datastore/query failure.
    pub async fn get(&self, tenant: &Uuid7, id: &Uuid7) -> Result<McpServerRecord> {
        let mut conn = self.database.acquire().await?;
        let row: Option<ServerRow> = sqlx::query_as(GET_SERVER)
            .bind(id)
            .bind(tenant)
            .fetch_optional(conn.as_mut())
            .await
            .map_err(query("read organization mcp server"))?;
        row.map(ServerRow::into_record)
            .ok_or_else(raise::mcp_server_not_found)
    }

    /// Registers a new remote HTTPS MCP server for `tenant`.
    ///
    /// Any write-only inline token is sealed to `(tenant, server_id)` inside the
    /// same transaction as the server row.
    ///
    /// # Errors
    /// Returns `UZ-MCP-004` if a required token is absent, `UZ-MCP-002` on a
    /// slug already taken or held for a published app, or datastore/query errors.
    pub async fn create(
        &self,
        tenant: &Uuid7,
        new: NewMcpServer,
        now: Timestamp,
    ) -> Result<McpServerRecord> {
        let app = self.resolve(new.slug.as_str()).await?;
        if app.and_then(Provider::mcp_resource).is_some() {
            return Err(raise::mcp_slug_taken());
        }
        let (token_body, auth_header) = validate_create_auth(
            new.auth_kind,
            new.token.as_ref(),
            new.auth_header.as_deref(),
        )?;
        let id = self.entropy.uuid7(now)?;
        let secret_key = token_body.as_ref().map(|_| mcp_token_key(&id));
        let mut tx = sqlx::Transaction::begin(self.database.acquire().await?, None)
            .await
            .map_err(query("begin organization mcp server create"))?;
        let announcement =
            if let (Some(key), Some(body)) = (secret_key.as_deref(), token_body.as_ref()) {
                self.vault
                    .tenant_upsert_in(&mut tx, tenant, key, body, now)
                    .await?
            } else {
                afd_turns::view::activity::Announcement::default()
            };
        let inserted: core::result::Result<ServerRow, sqlx::Error> = sqlx::query_as(INSERT_SERVER)
            .bind(&id)
            .bind(tenant)
            .bind(new.slug.as_str())
            .bind(&new.display_name)
            .bind(new.endpoint_url.as_str())
            .bind(new.auth_kind.as_str())
            .bind(secret_key.as_deref())
            .bind(auth_header.as_deref())
            .bind(new.enabled)
            .bind(now.to_sqlx())
            .fetch_one(&mut *tx)
            .await;
        match inserted {
            Ok(row) => {
                self.vault
                    .commit_activity(tx, announcement)
                    .await
                    .map_err(query("commit organization mcp server create"))?;
                Ok(row.into_record())
            }
            Err(err) if is_unique_violation(&err) => Err(raise::mcp_slug_taken()),
            Err(err) => Err(query("insert organization mcp server")(err)),
        }
    }

    /// Deletes an MCP server by id and removes its inline organization credential.
    ///
    /// # Errors
    /// Reports managed-server refusal or datastore/query failures.
    pub async fn delete(&self, tenant: &Uuid7, id: &Uuid7) -> Result<bool> {
        self.delete_authorized(tenant, id, true).await
    }

    /// Deletes an MCP server under its `FOR UPDATE` row lock, enforcing
    /// `allow_secret_write` against the locked row's `auth_kind` before deleting
    /// the server or its sealed `vault.tenant_secrets` credential.
    ///
    /// # Errors
    /// Returns `UZ-AUTH-022` when a credential-backed server is deleted without
    /// `secret:write`, refuses managed hosted apps, or reports datastore errors.
    pub async fn delete_authorized(
        &self,
        tenant: &Uuid7,
        id: &Uuid7,
        allow_secret_write: bool,
    ) -> Result<bool> {
        let mut tx = sqlx::Transaction::begin(self.database.acquire().await?, None)
            .await
            .map_err(query("begin MCP removal"))?;
        let Some(locked) = sqlx::query_as::<_, ServerRow>(LOCK_SERVER)
            .bind(id)
            .bind(tenant)
            .fetch_optional(&mut *tx)
            .await
            .map_err(query("lock organization mcp server"))?
            .map(ServerRow::into_record)
        else {
            tx.commit()
                .await
                .map_err(query("commit empty MCP removal"))?;
            return Ok(false);
        };
        if !allow_secret_write && locked.auth_kind != AuthKind::None {
            return Err(raise::mcp_credential_scope_required());
        }
        let removed: Option<(String, Option<String>, String)> = sqlx::query_as(DELETE_SERVER)
            .bind(id)
            .bind(tenant)
            .fetch_optional(&mut *tx)
            .await
            .map_err(query("delete organization mcp server"))?;
        if let Some((slug, secret, endpoint)) = &removed {
            if secret.as_ref() == Some(slug)
                && Provider::resolve_on(&mut tx, slug)
                    .await
                    .map_err(query("read the app behind an MCP server"))?
                    .and_then(Provider::mcp_resource)
                    == Some(endpoint.as_str())
            {
                return Err(super::hosted::managed_error());
            }
            if let Some(key) = secret
                .as_deref()
                .filter(|name| name.starts_with(MCP_TOKEN_KEY_PREFIX))
            {
                let _ = self.vault.tenant_delete_in(&mut tx, tenant, key).await?;
            }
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
