//! Extensible per-workspace webhook registration trait.
//!
//! Dynamic-webhook connectors implement [`WebhookRegistrar`] instead of adding
//! provider-specific `if`/`match` branches to [`crate::complete`].

use std::fmt;
use std::pin::Pin;

use af_crypto::secret::SecretString;

use crate::provider::Provider;
use crate::webhook_reg;

/// Boxed future returned by [`WebhookRegistrar`] methods.
pub type RegistrarFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Registers, extends, and cleans up a workspace-scoped vendor webhook.
pub trait WebhookRegistrar: fmt::Debug + Send + Sync {
    /// Connector provider owning this webhook.
    fn provider(&self) -> Provider;

    /// External vendor site/org identifier mapped to the workspace installation.
    fn external_account_id(&self) -> &str;

    /// Best-effort remote webhook registration; returns the vendor webhook ID on success.
    fn register<'a>(
        &'a self,
        client: &'a reqwest::Client,
        pinned: Option<&'a str>,
    ) -> RegistrarFuture<'a, Option<String>>;

    /// Best-effort remote webhook cleanup when an install was disconnected mid-flight.
    fn unregister<'a>(
        &'a self,
        client: &'a reqwest::Client,
        pinned: Option<&'a str>,
        webhook_id: &'a str,
    ) -> RegistrarFuture<'a, ()>;

    /// Extends a finite-TTL dynamic webhook's expiration window when supported.
    fn refresh<'a>(
        &'a self,
        _client: &'a reqwest::Client,
        _pinned: Option<&'a str>,
        _webhook_id: &'a str,
    ) -> RegistrarFuture<'a, bool> {
        Box::pin(async { true })
    }
}

/// Builds a [`WebhookRegistrar`] for renewing an existing finite-TTL dynamic
/// webhook installation. Future expiring connectors register here so the
/// background refresh worker stays provider-agnostic.
#[must_use]
pub fn refresh_registrar(
    provider: Provider,
    external_account_id: String,
    access_token: SecretString,
) -> Option<Box<dyn WebhookRegistrar>> {
    match provider {
        Provider::Jira => Some(Box::new(JiraWebhookRegistrar {
            cloud_id: external_account_id,
            access_token,
            webhook_url: String::new(),
        })),
        _ => None,
    }
}

/// Jira Cloud per-site dynamic webhook registrar.
pub(crate) struct JiraWebhookRegistrar {
    pub(crate) cloud_id: String,
    pub(crate) access_token: SecretString,
    pub(crate) webhook_url: String,
}

impl fmt::Debug for JiraWebhookRegistrar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JiraWebhookRegistrar")
            .field("cloud_id", &self.cloud_id)
            .finish_non_exhaustive()
    }
}

impl WebhookRegistrar for JiraWebhookRegistrar {
    fn provider(&self) -> Provider {
        Provider::Jira
    }

    fn external_account_id(&self) -> &str {
        &self.cloud_id
    }

    fn register<'a>(
        &'a self,
        client: &'a reqwest::Client,
        pinned: Option<&'a str>,
    ) -> RegistrarFuture<'a, Option<String>> {
        Box::pin(webhook_reg::register_jira(
            client,
            pinned,
            &self.cloud_id,
            self.access_token.expose(),
            &self.webhook_url,
        ))
    }

    fn unregister<'a>(
        &'a self,
        client: &'a reqwest::Client,
        pinned: Option<&'a str>,
        webhook_id: &'a str,
    ) -> RegistrarFuture<'a, ()> {
        Box::pin(webhook_reg::unregister_jira(
            client,
            pinned,
            &self.cloud_id,
            self.access_token.expose(),
            webhook_id,
        ))
    }

    fn refresh<'a>(
        &'a self,
        client: &'a reqwest::Client,
        pinned: Option<&'a str>,
        webhook_id: &'a str,
    ) -> RegistrarFuture<'a, bool> {
        Box::pin(webhook_reg::refresh_jira(
            client,
            pinned,
            &self.cloud_id,
            self.access_token.expose(),
            webhook_id,
        ))
    }
}

/// Zoho Desk per-organization dynamic webhook registrar.
pub(crate) struct ZohoWebhookRegistrar {
    pub(crate) desk_base: String,
    pub(crate) org_id: String,
    pub(crate) access_token: SecretString,
    pub(crate) webhook_url: String,
}

impl fmt::Debug for ZohoWebhookRegistrar {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ZohoWebhookRegistrar")
            .field("org_id", &self.org_id)
            .finish_non_exhaustive()
    }
}

impl WebhookRegistrar for ZohoWebhookRegistrar {
    fn provider(&self) -> Provider {
        Provider::Zoho
    }

    fn external_account_id(&self) -> &str {
        &self.org_id
    }

    fn register<'a>(
        &'a self,
        client: &'a reqwest::Client,
        pinned: Option<&'a str>,
    ) -> RegistrarFuture<'a, Option<String>> {
        Box::pin(webhook_reg::register_zoho(
            client,
            pinned,
            &self.desk_base,
            &self.org_id,
            self.access_token.expose(),
            &self.webhook_url,
        ))
    }

    fn unregister<'a>(
        &'a self,
        client: &'a reqwest::Client,
        pinned: Option<&'a str>,
        webhook_id: &'a str,
    ) -> RegistrarFuture<'a, ()> {
        Box::pin(webhook_reg::unregister_zoho(
            client,
            pinned,
            &self.desk_base,
            &self.org_id,
            self.access_token.expose(),
            webhook_id,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{JiraWebhookRegistrar, WebhookRegistrar as _, ZohoWebhookRegistrar};
    use crate::provider::Provider;
    use af_crypto::secret::SecretString;

    #[test]
    fn registrars_debug_without_exposing_secrets() {
        let jira = JiraWebhookRegistrar {
            cloud_id: "cloud-1".to_owned(),
            access_token: SecretString::new("secret-jira-token".to_owned()),
            webhook_url: "https://api.example/v1/connectors/jira/events".to_owned(),
        };
        let zoho = ZohoWebhookRegistrar {
            desk_base: "https://desk.zoho.com".to_owned(),
            org_id: "org-1".to_owned(),
            access_token: SecretString::new("secret-zoho-token".to_owned()),
            webhook_url: "https://api.example/v1/connectors/zoho/events".to_owned(),
        };
        assert_eq!(
            (jira.provider(), jira.external_account_id()),
            (Provider::Jira, "cloud-1")
        );
        assert_eq!(
            (zoho.provider(), zoho.external_account_id()),
            (Provider::Zoho, "org-1")
        );
        assert!(!format!("{jira:?}").contains("secret-jira"));
        assert!(!format!("{zoho:?}").contains("secret-zoho"));
        assert!(
            super::refresh_registrar(
                Provider::Jira,
                "cloud-1".to_owned(),
                SecretString::new("tok".to_owned()),
            )
            .is_some()
        );
        assert!(
            super::refresh_registrar(
                Provider::Zoho,
                "org-1".to_owned(),
                SecretString::new("tok".to_owned()),
            )
            .is_none()
        );
    }

    #[tokio::test]
    async fn registrars_handle_unreachable_cleanup_and_refresh() {
        let jira = JiraWebhookRegistrar {
            cloud_id: "cloud-1".to_owned(),
            access_token: SecretString::new("secret-jira-token".to_owned()),
            webhook_url: "https://api.example/v1/connectors/jira/events".to_owned(),
        };
        let zoho = ZohoWebhookRegistrar {
            desk_base: "https://desk.zoho.com".to_owned(),
            org_id: "org-1".to_owned(),
            access_token: SecretString::new("secret-zoho-token".to_owned()),
            webhook_url: "https://api.example/v1/connectors/zoho/events".to_owned(),
        };
        if let Ok(client) = afd_identity::direct(std::time::Duration::from_millis(50)).build() {
            jira.unregister(&client, Some("http://127.0.0.1:1"), "hook-1")
                .await;
            assert!(
                !jira
                    .refresh(&client, Some("http://127.0.0.1:1"), "hook-1")
                    .await
            );
            zoho.unregister(&client, Some("http://127.0.0.1:1"), "hook-2")
                .await;
            assert!(
                zoho.refresh(&client, Some("http://127.0.0.1:1"), "hook-2")
                    .await
            );
        }
    }
}
