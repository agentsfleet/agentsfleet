//! Provider-specific OAuth completion helpers for Jira, Zoho, and Linear:
//! site/organization discovery plus best-effort post-persist webhook
//! registration and per-workspace signing secret creation.

use af_core::credential::FIELD_ACCOUNTS_BASE;
use af_core::json::non_empty_str;
use af_crypto::secret::SecretString;
use jiff::Timestamp;
use serde_json::{Map, Value};

use crate::connect::Connectors;
use crate::error::{self, Result};
use crate::grant::{Grant, Install, InstallClaim, parse};
use crate::provider::Provider;
use crate::{jira, webhook_reg, zoho};

const WIRE_API_DOMAIN: &str = "api_domain";

/// Vendor webhook registration executed after the grant and signing secret have
/// landed in Postgres so synchronous vendor callbacks can verify immediately.
pub(super) enum PendingWebhook {
    Jira {
        cloud_id: String,
        access_token: SecretString,
        webhook_url: String,
        secret: SecretString,
    },
    Zoho {
        desk_base: String,
        org_id: String,
        access_token: SecretString,
        webhook_url: String,
        secret: SecretString,
    },
}

impl PendingWebhook {
    pub(super) fn external_account_id(&self) -> &str {
        match self {
            Self::Jira { cloud_id, .. } => cloud_id,
            Self::Zoho { org_id, .. } => org_id,
        }
    }
}

impl Connectors {
    /// Jira's grant, with site resolved and signing secret sealed before
    /// webhook registration.
    pub(super) async fn read_jira(
        &self,
        body: &Value,
        api_base_url: &str,
        connected_at: Timestamp,
    ) -> Result<(Grant, Option<PendingWebhook>)> {
        let access_token =
            non_empty_str(body, "access_token").ok_or_else(error::exchange_unreadable)?;
        let site =
            jira::resolve(&self.client, self.exchange.pinned_endpoint(), access_token).await?;
        let secret = webhook_reg::generate_secret(&self.entropy)?;

        let mut extras = Map::new();
        extras.insert(
            webhook_reg::HANDLE_WEBHOOK_SECRET.into(),
            secret.expose().into(),
        );
        let mut metadata = Map::new();
        metadata.insert(parse::HANDLE_LABEL.into(), site.name.into());
        metadata.insert(jira::HANDLE_SITE_URL.into(), site.url.into());

        let pending = webhook_reg::events_url(api_base_url, Provider::Jira, Some(&site.cloud_id))
            .map(|webhook_url| PendingWebhook::Jira {
                cloud_id: site.cloud_id.clone(),
                access_token: SecretString::new(access_token.to_owned()),
                webhook_url,
                secret,
            });
        let mut grant = parse::refresh_triple(Provider::Jira, body, None, connected_at, extras)
            .ok_or_else(error::exchange_unreadable)?;
        grant.install = Some(Install {
            external_account_id: site.cloud_id,
            claim: InstallClaim::Repoint,
            metadata,
        });
        Ok((grant, pending))
    }

    /// Zoho Desk's grant with regional Desk API host, organization discovery,
    /// and deferred webhook registration after `land_for`.
    pub(super) async fn read_zoho(
        &self,
        body: &Value,
        location: Option<&str>,
        api_base_url: &str,
        connected_at: Timestamp,
    ) -> Result<(Grant, Option<PendingWebhook>)> {
        let access_token =
            non_empty_str(body, "access_token").ok_or_else(error::exchange_unreadable)?;
        let base = zoho::accounts_base(location);
        let desk_base = zoho::resolve_desk_base(non_empty_str(body, WIRE_API_DOMAIN), location);
        let org_id = webhook_reg::resolve_zoho_org_id(
            &self.client,
            self.exchange.pinned_endpoint(),
            desk_base,
            access_token,
        )
        .await;
        let secret = webhook_reg::generate_secret(&self.entropy)?;

        let mut extras = Map::new();
        extras.insert(FIELD_ACCOUNTS_BASE.into(), base.into());
        extras.insert(
            webhook_reg::HANDLE_WEBHOOK_SECRET.into(),
            secret.expose().into(),
        );
        let pending = org_id
            .as_deref()
            .zip(webhook_reg::events_url(
                api_base_url,
                Provider::Zoho,
                org_id.as_deref(),
            ))
            .map(|(org, webhook_url)| PendingWebhook::Zoho {
                desk_base: desk_base.to_owned(),
                org_id: org.to_owned(),
                access_token: SecretString::new(access_token.to_owned()),
                webhook_url,
                secret,
            });
        let label = non_empty_str(body, WIRE_API_DOMAIN).unwrap_or(base);
        let (vault_label, install) = zoho_install(org_id, label, desk_base, &mut extras);
        let mut grant =
            parse::refresh_triple(Provider::Zoho, body, vault_label, connected_at, extras)
                .ok_or_else(error::exchange_unreadable)?;
        grant.install = install;
        Ok((grant, pending))
    }

    /// Executes a deferred per-workspace webhook registration after `land_for`.
    pub(super) async fn register_pending_webhook(
        &self,
        pending: &PendingWebhook,
    ) -> Option<String> {
        match pending {
            PendingWebhook::Jira {
                cloud_id,
                access_token,
                webhook_url,
                secret,
            } => {
                webhook_reg::register_jira(
                    &self.client,
                    self.exchange.pinned_endpoint(),
                    cloud_id,
                    access_token.expose(),
                    webhook_url,
                    secret,
                )
                .await
            }
            PendingWebhook::Zoho {
                desk_base,
                org_id,
                access_token,
                webhook_url,
                secret,
            } => {
                webhook_reg::register_zoho(
                    &self.client,
                    self.exchange.pinned_endpoint(),
                    desk_base,
                    org_id,
                    access_token.expose(),
                    webhook_url,
                    secret,
                )
                .await
            }
        }
    }

    pub(super) async fn cleanup_orphaned_webhook(
        &self,
        pending: &PendingWebhook,
        webhook_id: &str,
    ) {
        match pending {
            PendingWebhook::Jira {
                cloud_id,
                access_token,
                ..
            } => {
                webhook_reg::unregister_jira(
                    &self.client,
                    self.exchange.pinned_endpoint(),
                    cloud_id,
                    access_token.expose(),
                    webhook_id,
                )
                .await;
            }
            PendingWebhook::Zoho { .. } => {
                tracing::warn!(
                    provider = "zoho",
                    event = "connector_webhook_orphan_uncleaned"
                );
            }
        }
    }

    /// Linear's grant with best-effort organization discovery for inbound
    /// webhook routing.
    pub(super) async fn read_linear(&self, body: &Value, connected_at: Timestamp) -> Result<Grant> {
        let access_token =
            non_empty_str(body, "access_token").ok_or_else(error::exchange_unreadable)?;
        let org_id = webhook_reg::resolve_linear_org_id(
            &self.client,
            self.exchange.pinned_endpoint(),
            access_token,
        )
        .await;
        let (vault_label, install) = org_id.map_or_else(
            || (Some(Provider::Linear.display_name()), None),
            |id| {
                let mut metadata = Map::new();
                metadata.insert(
                    parse::HANDLE_LABEL.into(),
                    Provider::Linear.display_name().into(),
                );
                (
                    None,
                    Some(Install {
                        external_account_id: id,
                        claim: InstallClaim::Repoint,
                        metadata,
                    }),
                )
            },
        );
        let mut grant = parse::refresh_triple(
            Provider::Linear,
            body,
            vault_label,
            connected_at,
            Map::new(),
        )
        .ok_or_else(error::exchange_unreadable)?;
        grant.install = install;
        Ok(grant)
    }
}

fn zoho_install<'a>(
    org_id: Option<String>,
    label: &'a str,
    api_domain: &str,
    extras: &mut Map<String, Value>,
) -> (Option<&'a str>, Option<Install>) {
    let Some(org) = org_id else {
        extras.insert(webhook_reg::HANDLE_API_DOMAIN.into(), api_domain.into());
        return (Some(label), None);
    };
    let mut metadata = Map::new();
    metadata.insert(parse::HANDLE_LABEL.into(), label.into());
    metadata.insert(webhook_reg::HANDLE_API_DOMAIN.into(), api_domain.into());
    (
        None,
        Some(Install {
            external_account_id: org,
            claim: InstallClaim::Repoint,
            metadata,
        }),
    )
}
