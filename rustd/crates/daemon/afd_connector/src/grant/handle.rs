//! Opened grant handle wrapper, webhook secret reader, and install renewal claims.

use std::fmt;
use std::time::Duration;

use af_core::id::Uuid7;
use af_core::json::non_empty_str;
use af_crypto::secret::{SecretBytes, SecretString};
use afd_vault::SecretName;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use serde_json::Value;

use super::Grants;
use super::parse::HANDLE_BOT_TOKEN;
use crate::error::{Result, query};
use crate::jira;
use crate::provider::Provider;
use crate::{sql, webhook_reg};

/// Opened connector handle with redacted `Debug` so refresh/access tokens
/// cannot leak through debug formatting.
///
/// Combines the vault credential document with non-secret routing fields
/// loaded from `connector.installs`.
pub struct ConnectorHandle {
    raw: Value,
    external_account_id: Option<String>,
    metadata: Option<Value>,
}

impl fmt::Debug for ConnectorHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ConnectorHandle(<redacted>)")
    }
}

impl ConnectorHandle {
    /// Wraps a verified landed grant JSON document alongside optional
    /// `connector.installs` account identifier and public metadata.
    #[must_use]
    pub const fn new(
        raw: Value,
        external_account_id: Option<String>,
        metadata: Option<Value>,
    ) -> Self {
        Self {
            raw,
            external_account_id,
            metadata,
        }
    }

    /// Underlying JSON value for credential broker minting.
    #[must_use]
    pub const fn raw(&self) -> &Value {
        &self.raw
    }

    /// Reads a non-empty string metadata field, resolving canonical install
    /// account ids (`cloud_id`, `org_id`) from `external_account_id`, then
    /// `connector.installs.metadata`, then the raw handle fallback.
    #[must_use]
    pub fn field(&self, key: &str) -> Option<&str> {
        if matches!(key, jira::HANDLE_CLOUD_ID | webhook_reg::HANDLE_ORG_ID)
            && let Some(id) = self
                .external_account_id
                .as_deref()
                .filter(|id| !id.is_empty())
        {
            return Some(id);
        }
        self.metadata
            .as_ref()
            .and_then(|meta| non_empty_str(meta, key))
            .or_else(|| non_empty_str(&self.raw, key))
    }

    /// Reads a direct bearer/bot token when the handle carries one (`bot_token`
    /// or `access_token`).
    #[must_use]
    pub fn direct_token(&self) -> Option<SecretString> {
        non_empty_str(&self.raw, HANDLE_BOT_TOKEN)
            .or_else(|| non_empty_str(&self.raw, "access_token"))
            .map(|token| SecretString::new(token.to_owned()))
    }
}

impl Grants {
    /// Opens a workspace's landed handle for `provider` for outbound posting or
    /// broker token minting.
    ///
    /// # Errors
    /// Reports a datastore failure or envelope decryption error.
    pub async fn grant_handle(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> Result<Option<ConnectorHandle>> {
        Ok(self
            .landed_handle_with_install(workspace, provider)
            .await?
            .map(|(raw, install)| {
                let (external_account_id, metadata) = install.map_or((None, None), |row| {
                    (Some(row.external_account_id), Some(row.metadata))
                });
                ConnectorHandle::new(raw, external_account_id, metadata)
            }))
    }

    /// Reads a per-workspace manual Admin UI webhook signing secret for
    /// `provider` from the optional `<provider>-webhook-secret` workspace vault entry.
    ///
    /// # Errors
    /// Reports a datastore failure or envelope decryption error.
    pub async fn workspace_webhook_secret(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> Result<Option<SecretBytes>> {
        let Some(key) = webhook_reg::webhook_secret_key(provider) else {
            return Ok(None);
        };
        let name = SecretName::parse(key)?;
        let Some(stored) = self.vault.load_with_kind(workspace, &name).await? else {
            return Ok(None);
        };
        if stored.kind != afd_vault::Kind::WebhookSecret {
            return Ok(None);
        }
        Ok(parse_secret_bytes(stored.bytes.expose()))
    }

    /// Public installation routing and webhook verification metadata for one
    /// workspace provider (`connector.installs`), without opening vault secrets.
    ///
    /// # Errors
    /// Reports a datastore failure while reading `connector.installs`.
    pub async fn install_webhook_context(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> Result<Option<InstallWebhookContext>> {
        let mut conn = self.database.acquire().await?;
        let row = super::install_rows::workspace_install_on(&mut conn, workspace, provider).await?;
        Ok(row.map(|install| InstallWebhookContext {
            external_account_id: install.external_account_id,
            webhook_id: non_empty_str(&install.metadata, webhook_reg::HANDLE_WEBHOOK_ID)
                .map(str::to_owned),
            api_domain: non_empty_str(&install.metadata, webhook_reg::HANDLE_API_DOMAIN)
                .map(str::to_owned),
        }))
    }

    /// Persists a vendor webhook identifier into `connector.installs.metadata`
    /// for the matching workspace, provider, and external account without
    /// re-sealing the vaulted grant. Returns the updated row count.
    ///
    /// # Errors
    /// Reports a datastore failure while updating the install row.
    pub async fn set_install_webhook_id(
        &self,
        workspace: &Uuid7,
        provider: Provider,
        external_account_id: &str,
        webhook_id: &str,
    ) -> Result<u64> {
        let mut conn = self.database.acquire().await?;
        let done = sqlx::query(sql::SET_INSTALL_WEBHOOK_ID)
            .bind(workspace)
            .bind(provider.id())
            .bind(webhook_id)
            .bind(external_account_id)
            .execute(&mut *conn)
            .await
            .map_err(query("record a connector install"))?;
        Ok(done.rows_affected())
    }

    /// Atomically claims up to `limit` stale dynamic webhook installs for
    /// `provider` (`updated_at <= cutoff`) using `FOR UPDATE SKIP LOCKED`,
    /// recording a `metadata->>'webhook_refresh_claimed_at'` lease (`claimed_at`,
    /// expiring at `lease_cutoff`) while leaving `updated_at` untouched until
    /// renewal succeeds.
    ///
    /// # Errors
    /// Reports a datastore failure while claiming rows from `connector.installs`.
    pub async fn claim_stale_webhooks(
        &self,
        provider: Provider,
        cutoff: Timestamp,
        lease_cutoff: Timestamp,
        claimed_at: Timestamp,
        limit: i64,
    ) -> Result<Vec<StaleWebhook>> {
        let mut conn = self.database.acquire().await?;
        sqlx::query_as::<_, StaleWebhook>(sql::CLAIM_STALE_WEBHOOKS)
            .bind(provider.id())
            .bind(cutoff.to_sqlx())
            .bind(lease_cutoff.to_sqlx())
            .bind(claimed_at.to_string())
            .bind(limit)
            .fetch_all(&mut *conn)
            .await
            .map_err(query("claim stale connector webhooks"))
    }

    /// When the next dynamic webhook of `provider` is due for renewal: `age`
    /// after it was last renewed, and `lease` after a renewal that did not
    /// finish was claimed. `None` when no workspace holds one.
    ///
    /// # Errors
    /// Reports a datastore failure while reading `connector.installs`.
    pub async fn next_webhook_refresh(
        &self,
        provider: Provider,
        age: Duration,
        lease: Duration,
    ) -> Result<Option<Timestamp>> {
        let mut conn = self.database.acquire().await?;
        let due: Option<jiff_sqlx::Timestamp> = sqlx::query_scalar(sql::NEXT_WEBHOOK_REFRESH)
            .bind(provider.id())
            .bind(age.as_secs_f64())
            .bind(lease.as_secs_f64())
            .fetch_one(&mut *conn)
            .await
            .map_err(query("read the next connector webhook renewal"))?;
        Ok(due.map(jiff_sqlx::Timestamp::to_jiff))
    }
}

/// Public installation metadata needed to verify dynamic provider webhooks
/// (`Zoho Desk` regional JWKS host + `webhookId` audience, `Jira` `cloud_id`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallWebhookContext {
    /// External vendor account/site/organization identifier.
    pub external_account_id: String,
    /// Remote webhook identifier returned at Connect time, if registered.
    pub webhook_id: Option<String>,
    /// Regional API base domain (e.g. `https://desk.zoho.in`), if applicable.
    pub api_domain: Option<String>,
}

/// One workspace's dynamic webhook installation due for periodic TTL refresh.
#[derive(Debug, Clone, PartialEq, Eq, sqlx::FromRow)]
pub struct StaleWebhook {
    /// Owning workspace.
    pub workspace_id: Uuid7,
    /// External vendor account/site identifier (`cloud_id`).
    pub external_account_id: String,
    /// Remote webhook identifier to extend via provider API.
    pub webhook_id: String,
}

fn parse_secret_bytes(raw: &[u8]) -> Option<SecretBytes> {
    if let Ok(value) = serde_json::from_slice::<Value>(raw) {
        let field = non_empty_str(&value, "signing_secret")
            .or_else(|| non_empty_str(&value, "webhook_secret"))
            .or_else(|| non_empty_str(&value, "secret"));
        if let Some(secret) = field {
            return Some(SecretBytes::new(secret.as_bytes().to_vec()));
        }
        return None;
    }
    let trimmed = std::str::from_utf8(raw).ok()?.trim();
    (!trimmed.is_empty()).then(|| SecretBytes::new(trimmed.as_bytes().to_vec()))
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{ConnectorHandle, parse_secret_bytes};

    #[test]
    fn handle_debug_is_redacted_and_secret_bytes_parse_json_or_plain() {
        let handle = ConnectorHandle::new(
            json!({"access_token": "tok-secret"}),
            Some("cloud-42".into()),
            Some(json!({"site_url": "https://acme.atlassian.net", "label": "Acme"})),
        );
        assert_eq!(format!("{handle:?}"), "ConnectorHandle(<redacted>)");
        assert_eq!(handle.field("cloud_id"), Some("cloud-42"));
        assert_eq!(handle.field("org_id"), Some("cloud-42"));
        assert_eq!(handle.field("site_url"), Some("https://acme.atlassian.net"));
        assert_eq!(handle.field("label"), Some("Acme"));
        assert_eq!(handle.field("access_token"), Some("tok-secret"));
        assert_eq!(
            parse_secret_bytes(br#"{"secret":"abc"}"#)
                .as_ref()
                .map(af_crypto::secret::SecretBytes::expose),
            Some(&b"abc"[..])
        );
        assert!(parse_secret_bytes(br#"{"other":"abc"}"#).is_none());
        assert_eq!(
            parse_secret_bytes(b"  raw-secret \n")
                .as_ref()
                .map(af_crypto::secret::SecretBytes::expose),
            Some(&b"raw-secret"[..])
        );
        assert!(parse_secret_bytes(b"   ").is_none());
    }
}
