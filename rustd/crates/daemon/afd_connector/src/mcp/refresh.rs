//! Refresh a hosted grant in the existing vault without holding a PostgreSQL
//! connection or row lock across external OAuth HTTP I/O.
use af_core::error_code;
use af_core::id::Uuid7;
use afd_db::Db;
use afd_vault::{Kind, SecretBody, SecretName, Vault};
use jiff::Timestamp;
use serde_json::Value;

use crate::{
    app::PlatformApp,
    error::{Result, raise},
    provider::Provider,
    registry::Archetype,
};

#[derive(Debug, Clone)]
pub(crate) struct HostedRefresh {
    pub admin: Uuid7,
    pub client: reqwest::Client,
    pub(super) endpoint_override: Option<String>,
}

impl HostedRefresh {
    pub(super) async fn ensure(
        &self,
        _db: &Db,
        vault: &Vault,
        workspace: &Uuid7,
        provider: Provider,
        now: Timestamp,
    ) -> Result<()> {
        let name = SecretName::parse(provider.grant_key())?;
        let opened = vault
            .load_with_kind(workspace, &name)
            .await?
            .filter(|opened| opened.kind == Kind::Connection)
            .ok_or_else(raise::mcp_secret_not_found)?;
        let current: Value = serde_json::from_slice(opened.bytes.expose())?;
        if !expired(&current, now) {
            return Ok(());
        }
        let refresh = current
            .get("refresh_token")
            .and_then(Value::as_str)
            .ok_or_else(reconnect)?;
        let renewed = self.exchange(vault, provider, refresh, now).await?;
        let raw = serde_json::value::to_raw_value(&renewed)?;
        let body = SecretBody::parse(&raw, Kind::Connection)?;
        let outcome = vault
            .rewrite(workspace, &name, |locked_bytes| {
                let latest: Value = serde_json::from_slice(locked_bytes.expose())?;
                if !expired(&latest, now) {
                    return Ok::<_, crate::Error>(None);
                }
                Ok(Some(body))
            })
            .await?;
        match outcome {
            Ok(afd_vault::Rewritten::Absent) => Err(raise::mcp_secret_not_found()),
            Ok(afd_vault::Rewritten::Replaced | afd_vault::Rewritten::Kept) => Ok(()),
            Err(err) => Err(err),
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
        let resource = provider.mcp_resource().ok_or_else(reconnect)?;
        let secret =
            std::str::from_utf8(app.client_secret.expose()).map_err(|_invalid| reconnect())?;
        let result = self
            .client
            .post(
                self.endpoint_override
                    .as_deref()
                    .unwrap_or(flow.token_endpoint),
            )
            .timeout(super::DEFAULT_PROBE_TIMEOUT)
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh),
                ("resource", resource),
                ("client_id", app.client_id.as_str()),
                ("client_secret", secret),
            ])
            .send()
            .await
            .map_err(|failure| {
                let code = error_code::MCP_PROBE_FAILED.as_str();
                let reason = failure.without_url().to_string();
                let prov = provider.id();
                tracing::warn!(
                    error_code = code,
                    provider = prov,
                    reason,
                    event = "mcp_oauth_refresh_transport_failed"
                );
                raise::mcp_probe_failed("OAuth provider unavailable")
            })?;
        if !result.status().is_success() {
            let code = error_code::CONNECTOR_OAUTH_EXCHANGE_FAILED.as_str();
            let status = result.status().as_u16();
            let prov = provider.id();
            tracing::warn!(
                error_code = code,
                provider = prov,
                status,
                event = "mcp_oauth_refresh_rejected"
            );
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

fn expired(handle: &Value, now: Timestamp) -> bool {
    handle
        .get("expires_at_ms")
        .and_then(Value::as_i64)
        .is_some_and(|expiration| expiration <= now.as_millisecond())
}

fn reconnect() -> crate::Error {
    raise::mcp_probe_failed("Sign in to this provider again")
}
