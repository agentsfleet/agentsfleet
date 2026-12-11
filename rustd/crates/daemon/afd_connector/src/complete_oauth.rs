//! Provider-specific OAuth completion helpers for Jira, Zoho, and Linear
//! (`M269_002` §1): site/organization discovery plus best-effort webhook
//! registration and per-workspace signing secret creation.

use af_core::credential::FIELD_ACCOUNTS_BASE;
use af_core::json::non_empty_str;
use jiff::Timestamp;
use serde_json::{Map, Value};

use crate::connect::Connectors;
use crate::error::{self, Result};
use crate::grant::{Grant, Install, InstallClaim, parse};
use crate::provider::Provider;
use crate::{jira, webhook_reg, zoho};

const WIRE_API_DOMAIN: &str = "api_domain";

impl Connectors {
    /// Jira's grant, with the site it is scoped to resolved first and its
    /// per-workspace webhook registered best-effort (`M269_002` §1).
    pub(super) async fn read_jira(
        &self,
        body: &Value,
        redirect_uri: &str,
        connected_at: Timestamp,
    ) -> Result<Grant> {
        let access_token =
            non_empty_str(body, "access_token").ok_or_else(error::exchange_unreadable)?;
        let site =
            jira::resolve(&self.client, self.exchange.pinned_endpoint(), access_token).await?;
        let secret = webhook_reg::generate_secret(&self.entropy)?;
        let webhook_id = match webhook_reg::events_url_from_redirect(redirect_uri, Provider::Jira) {
            Some(url) => {
                webhook_reg::register_jira(
                    &self.client,
                    self.exchange.pinned_endpoint(),
                    &site.cloud_id,
                    access_token,
                    &url,
                    &secret,
                )
                .await
            }
            None => None,
        };

        let mut extras = Map::new();
        extras.insert(jira::HANDLE_CLOUD_ID.into(), site.cloud_id.clone().into());
        extras.insert(jira::HANDLE_SITE_URL.into(), site.url.into());
        extras.insert(
            webhook_reg::HANDLE_WEBHOOK_SECRET.into(),
            secret.expose().into(),
        );
        if let Some(id) = webhook_id {
            extras.insert(webhook_reg::HANDLE_WEBHOOK_ID.into(), id.into());
        }

        let mut grant =
            parse::refresh_triple(Provider::Jira, body, &site.name, connected_at, extras)
                .ok_or_else(error::exchange_unreadable)?;
        grant.install = Some(Install {
            external_account_id: site.cloud_id,
            claim: InstallClaim::Repoint,
        });
        Ok(grant)
    }

    /// Zoho Desk's grant with regional accounts base, organization discovery,
    /// and best-effort per-workspace webhook registration (`M269_002` §1).
    pub(super) async fn read_zoho(
        &self,
        body: &Value,
        location: Option<&str>,
        redirect_uri: &str,
        connected_at: Timestamp,
    ) -> Result<Grant> {
        let access_token =
            non_empty_str(body, "access_token").ok_or_else(error::exchange_unreadable)?;
        let base = zoho::accounts_base(location);
        let api_domain =
            non_empty_str(body, WIRE_API_DOMAIN).unwrap_or(webhook_reg::ZOHO_DEFAULT_API_BASE);
        let org_id = webhook_reg::resolve_zoho_org_id(
            &self.client,
            self.exchange.pinned_endpoint(),
            api_domain,
            access_token,
        )
        .await;
        let secret = webhook_reg::generate_secret(&self.entropy)?;
        let webhook_id = match (
            org_id.as_deref(),
            webhook_reg::events_url_from_redirect(redirect_uri, Provider::Zoho),
        ) {
            (Some(org), Some(url)) => {
                webhook_reg::register_zoho(
                    &self.client,
                    self.exchange.pinned_endpoint(),
                    api_domain,
                    org,
                    access_token,
                    &url,
                    &secret,
                )
                .await
            }
            _ => None,
        };

        let mut extras = Map::new();
        extras.insert(FIELD_ACCOUNTS_BASE.into(), base.into());
        extras.insert(webhook_reg::HANDLE_API_DOMAIN.into(), api_domain.into());
        extras.insert(
            webhook_reg::HANDLE_WEBHOOK_SECRET.into(),
            secret.expose().into(),
        );
        if let Some(ref org) = org_id {
            extras.insert(webhook_reg::HANDLE_ORG_ID.into(), org.clone().into());
        }
        if let Some(id) = webhook_id {
            extras.insert(webhook_reg::HANDLE_WEBHOOK_ID.into(), id.into());
        }
        let label = non_empty_str(body, WIRE_API_DOMAIN).unwrap_or(base);
        let mut grant = parse::refresh_triple(Provider::Zoho, body, label, connected_at, extras)
            .ok_or_else(error::exchange_unreadable)?;
        grant.install = org_id.map(|id| Install {
            external_account_id: id,
            claim: InstallClaim::Repoint,
        });
        Ok(grant)
    }

    /// Linear's grant with best-effort organization discovery for inbound
    /// webhook routing (`M269_002` §1).
    pub(super) async fn read_linear(&self, body: &Value, connected_at: Timestamp) -> Result<Grant> {
        let access_token =
            non_empty_str(body, "access_token").ok_or_else(error::exchange_unreadable)?;
        let org_id = webhook_reg::resolve_linear_org_id(
            &self.client,
            self.exchange.pinned_endpoint(),
            access_token,
        )
        .await;
        let mut grant = parse::refresh_triple(
            Provider::Linear,
            body,
            Provider::Linear.display_name(),
            connected_at,
            Map::new(),
        )
        .ok_or_else(error::exchange_unreadable)?;
        grant.install = org_id.map(|id| Install {
            external_account_id: id,
            claim: InstallClaim::Repoint,
        });
        Ok(grant)
    }
}
