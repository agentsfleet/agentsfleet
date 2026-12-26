//! Transactional MCP server update planning and locked write helpers.

use af_core::id::Uuid7;
use afd_vault::tenant::{MCP_TOKEN_KEY_PREFIX, mcp_token_key};
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;

use super::model::{
    AuthKind, McpEndpointUrl, McpServerPatch, McpServerRecord, validate_auth_header,
    validate_display_name, validate_inline_token,
};
use super::row::ServerRow;
use super::store::{LOCK_SERVER, McpServers};
use crate::Provider;
use crate::error::{Result, query, raise};

const UPDATE_SERVER: &str = include_str!("sql/update_server.sql");

impl McpServers {
    /// Updates an existing MCP server with optional optimistic concurrency (`If-Match`).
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
        self.update_authorized(tenant, id, patch, true, now).await
    }

    /// Updates an existing MCP server under its `FOR UPDATE` row lock, enforcing
    /// `allow_secret_write` against both the locked row's `auth_kind` and the
    /// requested `auth_kind` inside the transaction before checking version or
    /// mutating `vault.tenant_secrets`.
    ///
    /// # Errors
    /// Returns `UZ-AUTH-022` when touching a credential-backed server without
    /// `secret:write`, `UZ-MCP-001` if absent, `UZ-FLEET-003` (412) if
    /// `expected_version` is stale, `UZ-MCP-004` if a token is required, or
    /// validation errors.
    pub async fn update_authorized(
        &self,
        tenant: &Uuid7,
        id: &Uuid7,
        patch: McpServerPatch,
        allow_secret_write: bool,
        now: Timestamp,
    ) -> Result<McpServerRecord> {
        // Canonical lock order: lock `connector.mcp_servers` FIRST (`FOR UPDATE`),
        // then mutate `vault.tenant_secrets`, matching `delete_authorized()` so
        // concurrent PATCH and DELETE cannot AB-BA deadlock or bypass `secret:write`.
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
        let next_kind = patch.auth_kind.unwrap_or(current.auth_kind);
        if !allow_secret_write
            && (current.auth_kind != AuthKind::None || next_kind != AuthKind::None)
        {
            return Err(raise::mcp_credential_scope_required());
        }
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
