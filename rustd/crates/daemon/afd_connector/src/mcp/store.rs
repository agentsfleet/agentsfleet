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
    AuthKind, EnabledMcpServer, McpEndpointUrl, McpServerPatch, McpServerRecord, NewMcpServer,
    validate_auth_header, validate_create_auth, validate_display_name, validate_inline_token,
};
use super::probe::{DEFAULT_PROBE_TIMEOUT, HttpMcpProbe, McpProbe};
use super::row::{EnabledRow, ServerRow};
use crate::Provider;
use crate::error::{Result, query, raise};

const LIST_SERVERS: &str = include_str!("sql/list_servers.sql");
const LIST_ENABLED_SERVERS: &str = include_str!("sql/list_enabled_servers.sql");
const GET_SERVER: &str = include_str!("sql/get_server.sql");
const LOCK_SERVER: &str = include_str!("sql/lock_server.sql");
const INSERT_SERVER: &str = include_str!("sql/insert_server.sql");
const UPDATE_SERVER: &str = include_str!("sql/update_server.sql");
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
        let rows: Vec<ServerRow> = sqlx::query_as(LIST_SERVERS)
            .bind(tenant)
            .fetch_all(conn.as_mut())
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
        let rows: Vec<EnabledRow> = sqlx::query_as(LIST_ENABLED_SERVERS)
            .bind(tenant)
            .bind(afd_vault::Kind::McpToken.as_str())
            .bind(afd_vault::Kind::Connection.as_str())
            .fetch_all(conn)
            .await?;
        Ok(rows
            .into_iter()
            .filter_map(EnabledRow::into_enabled)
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

    /// Updates an existing MCP server with optional optimistic concurrency (`If-Match`).
    ///
    /// A blank/omitted `token` keeps the existing sealed token **only** when
    /// normalized HTTPS endpoint, `auth_kind`, and case-insensitive `auth_header`
    /// all match. Any routing change requires providing a replacement token.
    /// Saving with `AuthKind::None` removes any stored token for this server.
    ///
    /// # Errors
    /// Returns `UZ-MCP-001` if absent, `UZ-FLEET-003` (412) if `expected_version`
    /// is stale, `UZ-MCP-004` if a token is required, or validation errors.
    pub async fn update(
        &self,
        tenant: &Uuid7,
        id: &Uuid7,
        patch: McpServerPatch,
        now: Timestamp,
    ) -> Result<McpServerRecord> {
        // Canonical lock order: lock `connector.mcp_servers` FIRST (`FOR UPDATE`),
        // then mutate `vault.tenant_secrets`, matching `delete()` so concurrent
        // PATCH and DELETE cannot AB-BA deadlock and non-versioned callers see no TOCTOU.
        let mut tx = sqlx::Transaction::begin(self.database.acquire().await?, None)
            .await
            .map_err(query("begin organization mcp server update"))?;
        let current = sqlx::query_as::<_, ServerRow>(LOCK_SERVER)
            .bind(id)
            .bind(tenant)
            .fetch_optional(&mut *tx)
            .await
            .map_err(query("lock organization mcp server"))?
            .ok_or_else(raise::mcp_server_not_found)?
            .into_record();
        if patch
            .expected_version
            .is_some_and(|expected| expected != current.resource_version)
        {
            return Err(raise::mcp_version_conflict());
        }
        let managed = current.secret_name.as_deref() == Some(current.slug.as_str())
            && Provider::resolve_on(&mut tx, &current.slug)
                .await
                .map_err(query("read the app behind an MCP server"))?
                .and_then(Provider::mcp_resource)
                == Some(current.endpoint_url.as_str());
        let display_name = match patch.display_name.as_deref() {
            Some(name) => validate_display_name(name)?,
            None => current.display_name.clone(),
        };
        let supplied_token = patch
            .token
            .as_ref()
            .map(|secret| secret.expose().trim())
            .filter(|value| !value.is_empty());
        if managed {
            return self
                .update_managed_in(
                    tx,
                    tenant,
                    id,
                    &current,
                    &display_name,
                    supplied_token,
                    &patch,
                    now,
                )
                .await;
        }

        self.update_custom_in(
            tx,
            tenant,
            id,
            &current,
            &display_name,
            supplied_token,
            &patch,
            now,
        )
        .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal helper splitting custom MCP server patch path out of update"
    )]
    async fn update_custom_in(
        &self,
        mut tx: sqlx::Transaction<'static, sqlx::Postgres>,
        tenant: &Uuid7,
        id: &Uuid7,
        current: &McpServerRecord,
        display_name: &str,
        supplied_token: Option<&str>,
        patch: &McpServerPatch,
        now: Timestamp,
    ) -> Result<McpServerRecord> {
        let plan = plan_custom_update(current, patch, supplied_token)?;
        let enabled = patch.enabled.unwrap_or(current.enabled);
        let key_name = mcp_token_key(id);
        let (next_secret_name, credential_changed) = match &plan.token_action {
            TokenAction::Keep => (current.secret_name.clone(), false),
            TokenAction::Write(_) => (Some(key_name.clone()), true),
            TokenAction::Clear => (None, current.secret_name.is_some()),
        };
        let announcement = match plan.token_action {
            TokenAction::Keep => afd_turns::view::activity::Announcement::default(),
            TokenAction::Write(body) => {
                self.vault
                    .tenant_upsert_in(&mut tx, tenant, &key_name, &body, now)
                    .await?
            }
            TokenAction::Clear => {
                if let Some(existing) = current
                    .secret_name
                    .as_deref()
                    .filter(|name| name.starts_with(MCP_TOKEN_KEY_PREFIX))
                {
                    let _ = self
                        .vault
                        .tenant_delete_in(&mut tx, tenant, existing)
                        .await?;
                }
                afd_turns::view::activity::Announcement::default()
            }
        };
        let updated: Option<ServerRow> = sqlx::query_as(UPDATE_SERVER)
            .bind(id)
            .bind(tenant)
            .bind(display_name)
            .bind(&plan.endpoint_url)
            .bind(plan.auth_kind.as_str())
            .bind(next_secret_name.as_deref())
            .bind(plan.auth_header.as_deref())
            .bind(enabled)
            .bind(now.to_sqlx())
            .bind(patch.expected_version)
            .bind(credential_changed)
            .fetch_optional(&mut *tx)
            .await
            .map_err(query("update organization mcp server"))?;
        match updated {
            Some(row) => {
                self.vault
                    .commit_activity(tx, announcement)
                    .await
                    .map_err(query("commit organization mcp server update"))?;
                Ok(row.into_record())
            }
            None if patch.expected_version.is_some() => Err(raise::mcp_version_conflict()),
            None => Err(raise::mcp_server_not_found()),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal helper splitting managed hosted-MCP patch path out of update"
    )]
    async fn update_managed_in(
        &self,
        mut tx: sqlx::Transaction<'static, sqlx::Postgres>,
        tenant: &Uuid7,
        id: &Uuid7,
        current: &McpServerRecord,
        display_name: &str,
        supplied_token: Option<&str>,
        patch: &McpServerPatch,
        now: Timestamp,
    ) -> Result<McpServerRecord> {
        if supplied_token.is_some()
            || patch
                .endpoint_url
                .as_ref()
                .is_some_and(|url| url.as_str() != current.endpoint_url)
            || patch
                .auth_kind
                .is_some_and(|kind| kind != current.auth_kind)
            || patch.auth_header.is_some()
        {
            return Err(super::hosted::managed_error());
        }
        let enabled = patch.enabled.unwrap_or(current.enabled);
        let updated: Option<ServerRow> = sqlx::query_as(UPDATE_SERVER)
            .bind(id)
            .bind(tenant)
            .bind(display_name)
            .bind(&current.endpoint_url)
            .bind(current.auth_kind.as_str())
            .bind(current.secret_name.as_deref())
            .bind(current.auth_header.as_deref())
            .bind(enabled)
            .bind(now.to_sqlx())
            .bind(patch.expected_version)
            .bind(false)
            .fetch_optional(&mut *tx)
            .await
            .map_err(query("update hosted mcp server"))?;
        match updated {
            Some(row) => {
                tx.commit()
                    .await
                    .map_err(query("commit hosted mcp server update"))?;
                Ok(row.into_record())
            }
            None if patch.expected_version.is_some() => Err(raise::mcp_version_conflict()),
            None => Err(raise::mcp_server_not_found()),
        }
    }

    /// Deletes an MCP server by id and removes its inline organization credential.
    /// Returns `true` if a row was removed.
    ///
    /// # Errors
    /// Reports datastore unavailability or query failure.
    pub async fn delete(&self, tenant: &Uuid7, id: &Uuid7) -> Result<bool> {
        let mut tx = sqlx::Transaction::begin(self.database.acquire().await?, None)
            .await
            .map_err(query("begin MCP removal"))?;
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

struct CustomUpdatePlan {
    endpoint_url: String,
    auth_kind: AuthKind,
    auth_header: Option<String>,
    token_action: TokenAction,
}

fn plan_custom_update(
    current: &McpServerRecord,
    patch: &McpServerPatch,
    supplied_token: Option<&str>,
) -> Result<CustomUpdatePlan> {
    let current_endpoint_norm = McpEndpointUrl::parse(&current.endpoint_url)
        .map_or_else(|_| current.endpoint_url.clone(), |u| u.as_str().to_owned());
    let endpoint_url = patch.endpoint_url.as_ref().map_or_else(
        || current_endpoint_norm.clone(),
        |url| url.as_str().to_owned(),
    );
    let auth_kind = patch.auth_kind.unwrap_or(current.auth_kind);
    let raw_header = match &patch.auth_header {
        Some(value) => value.as_deref(),
        None if auth_kind == AuthKind::HeaderSecret => current.auth_header.as_deref(),
        None => None,
    };
    let (auth_header, token_action) = match auth_kind {
        AuthKind::None => {
            if supplied_token.is_some() || raw_header.is_some_and(|h| !h.trim().is_empty()) {
                return Err(raise::mcp_invalid_input(
                    "auth_kind=none accepts neither token nor auth_header",
                ));
            }
            (None, TokenAction::Clear)
        }
        AuthKind::BearerSecret => {
            if raw_header.is_some_and(|h| !h.trim().is_empty()) {
                return Err(raise::mcp_invalid_input(
                    "auth_kind=bearer_secret does not accept auth_header",
                ));
            }
            let routing_changed =
                current_endpoint_norm != endpoint_url || current.auth_kind != auth_kind;
            let action = resolve_token_action(
                supplied_token,
                current.secret_name.is_some(),
                routing_changed,
            )?;
            (None, action)
        }
        AuthKind::HeaderSecret => {
            let header = raw_header
                .map(validate_auth_header)
                .transpose()?
                .ok_or_else(|| {
                    raise::mcp_invalid_input("auth_kind=header_secret requires auth_header")
                })?;
            let same_header = current
                .auth_header
                .as_deref()
                .is_some_and(|existing| existing.eq_ignore_ascii_case(&header));
            let routing_changed = current_endpoint_norm != endpoint_url
                || current.auth_kind != auth_kind
                || !same_header;
            let action = resolve_token_action(
                supplied_token,
                current.secret_name.is_some(),
                routing_changed,
            )?;
            (Some(header), action)
        }
    };
    Ok(CustomUpdatePlan {
        endpoint_url,
        auth_kind,
        auth_header,
        token_action,
    })
}

enum TokenAction {
    Keep,
    Write(afd_vault::SecretBody),
    Clear,
}

fn resolve_token_action(
    supplied: Option<&str>,
    has_existing: bool,
    routing_changed: bool,
) -> Result<TokenAction> {
    if let Some(raw) = supplied {
        return Ok(TokenAction::Write(validate_inline_token(raw)?));
    }
    if has_existing && !routing_changed {
        return Ok(TokenAction::Keep);
    }
    Err(raise::mcp_secret_not_found())
}

fn is_unique_violation(err: &sqlx::Error) -> bool {
    err.as_database_error()
        .and_then(sqlx::error::DatabaseError::code)
        .is_some_and(|code| code == SQLSTATE_UNIQUE_VIOLATION)
}
