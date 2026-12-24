//! Refresh a hosted grant in the existing vault without holding a PostgreSQL
//! connection or row lock across external OAuth HTTP I/O.
use super::{DEFAULT_PROBE_TIMEOUT, McpServers};
use std::time::Duration;
use tokio::time::{Instant, sleep, timeout_at};

use af_core::id::Uuid7;
use af_crypto::constant_time::eq_secret;
use afd_vault::{Kind, OpenedSecret, SecretBody, SecretName, Vault};
use jiff::Timestamp;
use serde_json::Value;
use sqlx::postgres::types::PgInterval;

use crate::{
    app::PlatformApp,
    error::{Result, query, raise},
    provider::Provider,
    registry::Archetype,
};

// Allow time for the vault write after the bounded exchange.
const LEASE: Duration = Duration::from_secs(DEFAULT_PROBE_TIMEOUT.as_secs() * 2);
/// Claim for the serialized hosted refresh path.
pub(super) const CLAIM_HOSTED_REFRESH: &str = include_str!("sql/claim_refresh.sql");
/// Release only the lease the caller acquired.
pub(super) const RELEASE_HOSTED_REFRESH: &str = include_str!("sql/release_refresh.sql");

const POLL: Duration = Duration::from_millis(50);
const MAX_POLL: Duration = Duration::from_millis(500);

#[derive(sqlx::FromRow)]
struct Claim {
    refresh_expires_at: jiff_sqlx::Timestamp,
}

#[derive(Debug, Clone)]
pub(crate) struct HostedRefresh {
    pub admin: Uuid7,
    pub client: reqwest::Client,
    pub(super) endpoint_override: Option<String>,
}

impl HostedRefresh {
    pub(super) fn new(
        admin: Uuid7,
        client: reqwest::Client,
        endpoint_override: Option<String>,
    ) -> Self {
        Self {
            admin,
            client,
            endpoint_override,
        }
    }

    pub(super) async fn ensure(
        &self,
        servers: &McpServers,
        workspace: &Uuid7,
        provider: Provider,
        now: Timestamp,
    ) -> Result<()> {
        let name = SecretName::parse(provider.grant_key())?;
        let lease = PgInterval::try_from(LEASE)
            .map_err(|_overflow| raise::mcp_probe_failed("Invalid refresh lease interval"))?;
        let deadline = Instant::now() + LEASE;
        let mut delay = POLL;
        loop {
            if !expired(
                &read_grant(&load_connection_grant(&servers.vault, workspace, &name).await?)?,
                now,
            ) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(raise::mcp_probe_failed("Token refresh still in progress"));
            }
            // Include database waits in the exchange budget so a delayed owner
            // cannot start a new request after its claim has expired.
            let exchange_deadline = Instant::now() + DEFAULT_PROBE_TIMEOUT;
            let claim: Option<Claim> = sqlx::query_as(CLAIM_HOSTED_REFRESH)
                .bind(workspace)
                .bind(name.as_str())
                .bind(lease)
                .fetch_optional(servers.database.acquire().await?.as_mut())
                .await
                .map_err(query("claim hosted refresh"))?;
            if let Some(claim) = claim {
                // Only the lease survives the HTTP call. Re-read after claiming
                // in case a sibling renewed between our first read and UPDATE.
                let result = self
                    .renew(
                        &servers.vault,
                        workspace,
                        provider,
                        &name,
                        now,
                        exchange_deadline,
                    )
                    .await;
                sqlx::query(RELEASE_HOSTED_REFRESH)
                    .bind(workspace)
                    .bind(name.as_str())
                    .bind(claim.refresh_expires_at)
                    .execute(servers.database.acquire().await?.as_mut())
                    .await
                    .map_err(query("release hosted refresh"))?;
                return result;
            }
            sleep(delay).await;
            delay = (delay * 2).min(MAX_POLL);
        }
    }

    async fn renew(
        &self,
        vault: &Vault,
        workspace: &Uuid7,
        provider: Provider,
        name: &SecretName,
        now: Timestamp,
        exchange_deadline: Instant,
    ) -> Result<()> {
        let original = load_connection_grant(vault, workspace, name).await?;
        let latest = read_grant(&original)?;
        if !expired(&latest, now) {
            return Ok(());
        }
        let refresh = latest
            .get("refresh_token")
            .and_then(Value::as_str)
            .ok_or_else(reconnect)?;
        if Instant::now() >= exchange_deadline {
            return Err(raise::mcp_probe_failed("Token refresh timed out"));
        }
        let renewed = timeout_at(
            exchange_deadline,
            self.exchange(vault, provider, refresh, now),
        )
        .await
        .map_err(|_elapsed| raise::mcp_probe_failed("Token refresh timed out"))??;
        let raw = serde_json::value::to_raw_value(&renewed)?;
        let body = SecretBody::parse(&raw, Kind::Connection)?;
        let outcome = vault
            .rewrite(workspace, name, |locked_bytes| {
                Ok::<_, crate::Error>(
                    eq_secret(locked_bytes.expose(), original.bytes.expose()).then_some(body),
                )
            })
            .await??;
        match outcome {
            afd_vault::Rewritten::Replaced => Ok(()),
            afd_vault::Rewritten::Absent => Err(raise::mcp_secret_not_found()),
            afd_vault::Rewritten::Kept => {
                let current = load_connection_grant(vault, workspace, name).await?;
                if expired(&read_grant(&current)?, now) {
                    return Err(reconnect());
                }
                Ok(())
            }
        }
    }

    async fn exchange(
        &self,
        vault: &Vault,
        provider: Provider,
        refresh: &str,
        now: Timestamp,
    ) -> Result<serde_json::Map<String, Value>> {
        let app = PlatformApp::new(vault.clone())
            .credentials(&self.admin, provider)
            .await?
            .ok_or_else(|| raise::mcp_probe_failed("OAuth application is unavailable"))?;
        let Archetype::Oauth2(flow) = provider.archetype() else {
            return Err(reconnect());
        };
        let result = crate::exchange::token_request(
            &self.client,
            self.endpoint_override
                .as_deref()
                .unwrap_or(flow.token_endpoint),
            provider,
            &app,
            vec![("grant_type", "refresh_token"), ("refresh_token", refresh)],
        )?
        .send()
        .await
        .map_err(|_transport| raise::mcp_probe_failed("OAuth provider unavailable"))?;
        if !result.status().is_success() {
            return Err(reconnect());
        }
        let answer: Value = result.json().await.map_err(|_invalid| reconnect())?;
        let mut renewed = super::hosted::grant(provider, &answer, now).ok_or_else(reconnect)?;
        renewed
            .handle
            .entry("refresh_token")
            .or_insert_with(|| refresh.into());
        Ok(renewed.handle)
    }
}

async fn load_connection_grant(
    vault: &Vault,
    workspace: &Uuid7,
    name: &SecretName,
) -> Result<OpenedSecret> {
    vault
        .load_with_kind(workspace, name)
        .await?
        .filter(|opened| opened.kind == Kind::Connection)
        .ok_or_else(raise::mcp_secret_not_found)
}

fn read_grant(opened: &OpenedSecret) -> Result<Value> {
    Ok(serde_json::from_slice(opened.bytes.expose())?)
}

fn expired(handle: &Value, now: Timestamp) -> bool {
    handle
        .get("expires_at_ms")
        .and_then(Value::as_i64)
        .is_some_and(|expiration| expiration <= now.as_millisecond())
}

fn reconnect() -> crate::Error {
    raise::mcp_probe_failed("Sign in to this provider again")
}
