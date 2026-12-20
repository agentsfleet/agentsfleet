//! Refresh a hosted grant in the existing vault without holding a PostgreSQL
//! connection or row lock across external OAuth HTTP I/O.
use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use af_core::id::Uuid7;
use afd_vault::{Kind, SecretBody, SecretName, Vault};
use jiff::Timestamp;
use serde_json::Value;

use crate::{
    app::PlatformApp,
    error::{Result, raise},
    provider::Provider,
    registry::Archetype,
};

type RefreshGate = Arc<tokio::sync::Mutex<()>>;
type RefreshGates = Arc<Mutex<HashMap<(Uuid7, &'static str), Weak<tokio::sync::Mutex<()>>>>>;

#[derive(Debug, Clone)]
pub(crate) struct HostedRefresh {
    pub admin: Uuid7,
    pub client: reqwest::Client,
    pub(super) endpoint_override: Option<String>,
    inflight: RefreshGates,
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
            inflight: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub(super) async fn ensure(
        &self,
        vault: &Vault,
        workspace: &Uuid7,
        provider: Provider,
        now: Timestamp,
    ) -> Result<()> {
        let name = SecretName::parse(provider.grant_key())?;
        let current = load_connection_grant(vault, workspace, &name).await?;
        if !expired(&current, now) {
            return Ok(());
        }
        // Single-flight concurrent refreshes for the same (workspace, provider)
        // in memory so rotating single-use refresh tokens are exchanged once
        // without holding a Postgres connection or row lock across HTTP I/O.
        let gate = self.acquire_gate(workspace, provider);
        let _guard = gate.lock().await;
        let latest = load_connection_grant(vault, workspace, &name).await?;
        if !expired(&latest, now) {
            return Ok(());
        }
        let refresh = latest
            .get("refresh_token")
            .and_then(Value::as_str)
            .ok_or_else(reconnect)?;
        let renewed = self.exchange(vault, provider, refresh, now).await?;
        let raw = serde_json::value::to_raw_value(&renewed)?;
        let body = SecretBody::parse(&raw, Kind::Connection)?;
        let outcome = vault
            .rewrite(workspace, &name, |locked_bytes| {
                let stored: Value = serde_json::from_slice(locked_bytes.expose())?;
                Ok::<_, crate::Error>(expired(&stored, now).then_some(body))
            })
            .await??;
        if matches!(outcome, afd_vault::Rewritten::Absent) {
            return Err(raise::mcp_secret_not_found());
        }
        Ok(())
    }

    fn acquire_gate(&self, workspace: &Uuid7, provider: Provider) -> RefreshGate {
        let key = (workspace.clone(), provider.id());
        let mut gates = self.inflight.lock().unwrap_or_else(PoisonError::into_inner);
        gates.retain(|_, weak| weak.strong_count() > 0);
        if let Some(existing) = gates.get(&key).and_then(Weak::upgrade) {
            return existing;
        }
        let fresh = Arc::new(tokio::sync::Mutex::new(()));
        gates.insert(key, Arc::downgrade(&fresh));
        fresh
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
) -> Result<Value> {
    let opened = vault
        .load_with_kind(workspace, name)
        .await?
        .filter(|opened| opened.kind == Kind::Connection)
        .ok_or_else(raise::mcp_secret_not_found)?;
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
