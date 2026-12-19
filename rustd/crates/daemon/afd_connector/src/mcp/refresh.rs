//! Refresh a hosted grant in the existing vault. A row lock serializes rotating
//! refresh tokens across replicas and prevents a disconnect from being undone.
use af_core::id::Uuid7;
use afd_db::Db;
use afd_vault::{SecretBody, SecretName, Vault};
use jiff::Timestamp;
use serde_json::Value;

use crate::{
    app::PlatformApp,
    error::{Result, query, raise},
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
        db: &Db,
        vault: &Vault,
        workspace: &Uuid7,
        provider: Provider,
        now: Timestamp,
    ) -> Result<()> {
        let name = SecretName::parse(provider.grant_key())?;
        let current = vault
            .load(workspace, &name)
            .await?
            .ok_or_else(raise::mcp_secret_not_found)?;
        if !expired(&serde_json::from_slice(current.expose())?, now) {
            return Ok(());
        }
        let app = PlatformApp::new(vault.clone())
            .credentials(&self.admin, provider)
            .await?
            .ok_or_else(|| raise::mcp_probe_failed("OAuth application is unavailable"))?;
        let mut tx = sqlx::Transaction::begin(db.acquire().await?, None)
            .await
            .map_err(query("lock MCP grant"))?;
        sqlx::query(include_str!("sql/lock_grant.sql"))
            .bind(workspace)
            .bind(name.as_str())
            .execute(&mut *tx)
            .await
            .map_err(query("lock MCP grant"))?;
        let bytes = vault
            .load_on(&mut tx, workspace, &name)
            .await?
            .ok_or_else(raise::mcp_secret_not_found)?;
        let current: Value = serde_json::from_slice(bytes.expose())?;
        if !expired(&current, now) {
            return Ok(());
        }
        let refresh = current
            .get("refresh_token")
            .and_then(Value::as_str)
            .ok_or_else(reconnect)?;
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
        let raw = serde_json::value::to_raw_value(&renewed.handle)?;
        let body = SecretBody::parse(&raw, afd_vault::Kind::Connection)?;
        let notice = vault.replace_in(&mut tx, workspace, &name, &body).await?;
        vault
            .commit_activity(tx, notice)
            .await
            .map_err(query("commit refreshed MCP grant"))?;
        Ok(())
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
