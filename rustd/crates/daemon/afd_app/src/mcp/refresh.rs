//! Refresh a hosted grant in the existing vault without holding a PostgreSQL
//! connection or row lock across external OAuth HTTP I/O.
use super::{DEFAULT_PROBE_TIMEOUT, McpServers};
use std::time::Duration;
use tokio::time::{Instant, sleep, timeout_at};

use af_core::id::Uuid7;
use af_crypto::constant_time::eq_secret;
use afd_vault::{Kind, OpenedSecret, SecretBody, Vault};
use jiff::Timestamp;
use serde_json::Value;
use sqlx::postgres::types::PgInterval;

use crate::{
    app::PlatformApp,
    error::{Result, detail, query, raise},
    provider::Provider,
};

// Allow time for the vault write after the bounded exchange.
// limit: TL20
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
    pub(super) async fn ensure(
        &self,
        servers: &McpServers,
        tenant: &Uuid7,
        provider: Provider,
        now: Timestamp,
    ) -> Result<()> {
        let name = provider.grant_key();
        let lease = PgInterval::try_from(LEASE)
            .map_err(|_overflow| raise::mcp_probe_failed(detail::MCP_REFRESH_LEASE_INVALID))?;
        let deadline = Instant::now() + LEASE;
        let mut delay = POLL;
        loop {
            if !expired(
                &read_grant(&load_connection_grant(&servers.vault, tenant, name).await?)?,
                now,
            ) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(raise::mcp_probe_failed(detail::MCP_REFRESH_IN_PROGRESS));
            }
            let exchange_deadline = Instant::now() + DEFAULT_PROBE_TIMEOUT;
            let claim: Option<Claim> = sqlx::query_as(CLAIM_HOSTED_REFRESH)
                .bind(tenant)
                .bind(name)
                .bind(lease)
                .fetch_optional(servers.database.acquire().await?.as_mut())
                .await
                .map_err(query("claim hosted refresh"))?;
            if let Some(claim) = claim {
                let result = self
                    .renew(
                        &servers.vault,
                        tenant,
                        provider,
                        name,
                        now,
                        exchange_deadline,
                    )
                    .await;
                sqlx::query(RELEASE_HOSTED_REFRESH)
                    .bind(tenant)
                    .bind(name)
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
        tenant: &Uuid7,
        provider: Provider,
        name: &str,
        now: Timestamp,
        exchange_deadline: Instant,
    ) -> Result<()> {
        let original = load_connection_grant(vault, tenant, name).await?;
        let latest = read_grant(&original)?;
        if !expired(&latest, now) {
            return Ok(());
        }
        let refresh = latest
            .get("refresh_token")
            .and_then(Value::as_str)
            .ok_or_else(reconnect)?;
        if Instant::now() >= exchange_deadline {
            return Err(raise::mcp_probe_failed(detail::MCP_REFRESH_TIMED_OUT));
        }
        let renewed = timeout_at(
            exchange_deadline,
            self.exchange(vault, provider, refresh, now),
        )
        .await
        .map_err(|_elapsed| raise::mcp_probe_failed(detail::MCP_REFRESH_TIMED_OUT))??;
        let raw = serde_json::value::to_raw_value(&renewed)?;
        let body = SecretBody::parse(&raw, Kind::Connection)?;
        let outcome = vault
            .tenant_rewrite(tenant, name, |locked_bytes| {
                Ok::<_, crate::Error>(
                    eq_secret(locked_bytes.expose(), original.bytes.expose()).then_some(body),
                )
            })
            .await??;
        match outcome {
            afd_vault::Rewritten::Replaced => Ok(()),
            afd_vault::Rewritten::Absent => Err(raise::mcp_secret_not_found()),
            afd_vault::Rewritten::Kept => {
                let current = load_connection_grant(vault, tenant, name).await?;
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
            .ok_or_else(|| raise::mcp_probe_failed(detail::MCP_OAUTH_APP_UNAVAILABLE))?;
        let token_url = &provider.hosted().ok_or_else(reconnect)?.sign_in.token_url;
        let result = crate::exchange::token_request(
            &self.client,
            self.endpoint_override.as_deref().unwrap_or(token_url),
            provider,
            &app,
            vec![("grant_type", "refresh_token"), ("refresh_token", refresh)],
        )?
        .send()
        .await
        .map_err(|_transport| raise::mcp_probe_failed(detail::MCP_OAUTH_UNREACHABLE))?;
        if !result.status().is_success() {
            return Err(classify_refresh_status(result.status()));
        }
        let answer: Value = result.json().await.map_err(|_invalid| reconnect())?;
        let mut renewed = super::hosted::grant(&answer, now).ok_or_else(reconnect)?;
        renewed
            .handle
            .entry("refresh_token")
            .or_insert_with(|| refresh.into());
        Ok(renewed.handle)
    }
}

async fn load_connection_grant(vault: &Vault, tenant: &Uuid7, name: &str) -> Result<OpenedSecret> {
    vault
        .tenant_load_with_kind(tenant, name)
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

fn classify_refresh_status(status: reqwest::StatusCode) -> crate::Error {
    if matches!(
        status,
        reqwest::StatusCode::BAD_REQUEST
            | reqwest::StatusCode::UNAUTHORIZED
            | reqwest::StatusCode::FORBIDDEN
    ) {
        reconnect()
    } else {
        raise::mcp_probe_failed(detail::MCP_OAUTH_UNREACHABLE)
    }
}

fn reconnect() -> crate::Error {
    raise::mcp_probe_failed(detail::MCP_SIGN_IN_AGAIN)
}

#[cfg(test)]
mod tests {
    use reqwest::StatusCode;

    use super::{classify_refresh_status, detail};

    #[test]
    fn refresh_status_distinguishes_sign_in_refusals_from_provider_outages() {
        for auth_refusal in [
            StatusCode::BAD_REQUEST,
            StatusCode::UNAUTHORIZED,
            StatusCode::FORBIDDEN,
        ] {
            let err = classify_refresh_status(auth_refusal);
            assert_eq!(err.detail(), detail::MCP_SIGN_IN_AGAIN, "{auth_refusal}");
        }
        for transient in [
            StatusCode::REQUEST_TIMEOUT,
            StatusCode::TOO_MANY_REQUESTS,
            StatusCode::INTERNAL_SERVER_ERROR,
            StatusCode::BAD_GATEWAY,
            StatusCode::SERVICE_UNAVAILABLE,
        ] {
            let err = classify_refresh_status(transient);
            assert_eq!(err.detail(), detail::MCP_OAUTH_UNREACHABLE, "{transient}");
        }
    }
}
