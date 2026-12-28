//! A connection's life outside the round-trip that made it: what a workspace
//! has, what it COULD have, and letting one go.
//!
//! [`crate::connect`] and [`crate::complete`] own the four steps that produce a
//! grant. These three answer about grants that already exist, and they are on
//! the same value because they act through the same two handles a round-trip
//! does — the deployment's app bags and the workspace's own vault. A second
//! type over the same pair would be a second thing for a composition root to
//! build and a second seam for a suite to stub.
//!
//! # One pooled connection answers the catalogue
//!
//! `configured` is a fact about the DEPLOYMENT and `connected` a fact about the
//! workspace, so the two come from different vaults and neither depends on the
//! other. Both reads run sequentially on one acquired connection so a single
//! request never holds two pool slots. Only public labels leave the opened
//! workspace handles.

use std::collections::{BTreeMap, BTreeSet};

use af_core::id::Uuid7;
use af_crypto::secret::SecretBytes;

use crate::connect::Apps;
use crate::error::Result;
use crate::grant::{Connection, Forgotten};
use crate::mcp::{McpServerRecord, McpServers};
use crate::provider::Provider;
use crate::registry::catalogue::App;

/// One row of what this workspace can connect to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Catalogued {
    /// The published app this row is about.
    pub app: &'static App,
    /// Whether an operator has configured this deployment's app for it.
    ///
    /// Platform-wide: false here means nobody in this deployment can connect
    /// the provider, whatever their workspace holds.
    pub configured: bool,
    /// Whether THIS workspace holds a landed grant for it.
    pub connected: bool,
    /// The public name of the saved connection, when supplied.
    pub label: Option<String>,
}

impl Apps {
    /// What `provider` signs its deliveries to this DEPLOYMENT with.
    ///
    /// Read from the admin workspace's `app-<provider>` bag rather than from a
    /// tenant's, because the secret belongs to the app registration this
    /// deployment owns — one secret for every workspace that installed it.
    /// Slack's is the only one today; see [`crate::app::PlatformApp`] on why it
    /// lives in the same document as the OAuth pair.
    ///
    /// This crate still verifies nothing. It hands the secret to the caller and
    /// `af_webhook` does the checking, which is the split the module note
    /// states: one wall for every surface that has one.
    ///
    /// `Ok(None)` for a deployment that has configured no app for `provider`,
    /// or an app carrying no signing secret — both are `UZ-WH-020` one layer
    /// up, and neither is a delivery accepted unverified.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and an envelope that would not
    /// open.
    pub async fn signing_secret(
        &self,
        admin: &Uuid7,
        provider: Provider,
    ) -> Result<Option<SecretBytes>> {
        self.app.signing_secret(admin, provider).await
    }

    /// Reads the platform OAuth `client_secret` for `provider` from the admin
    /// workspace's `app-<provider>` bag (used to verify Atlassian OAuth 2.0
    /// `Authorization: Bearer <HS256 JWT>` dynamic webhook deliveries).
    ///
    /// # Errors
    /// Reports a datastore or vault error.
    pub async fn app_client_secret(
        &self,
        admin: &Uuid7,
        provider: Provider,
    ) -> Result<Option<SecretBytes>> {
        Ok(self
            .app
            .credentials(admin, provider)
            .await?
            .and_then(|creds| creds.client_secret))
    }

    /// Reads the per-organization manual Admin UI webhook signing secret for `provider`.
    ///
    /// # Errors
    /// Reports a datastore or vault error.
    pub async fn tenant_webhook_secret(
        &self,
        tenant: &Uuid7,
        provider: Provider,
    ) -> Result<Option<SecretBytes>> {
        self.grants.tenant_webhook_secret(tenant, provider).await
    }

    /// Reads public installation metadata (`external_account_id`, `webhook_id`,
    /// `api_domain`) for `tenant` and `provider`.
    ///
    /// # Errors
    /// Reports a datastore failure while querying `app.connections`.
    pub async fn install_webhook_context(
        &self,
        tenant: &Uuid7,
        provider: Provider,
    ) -> Result<Option<crate::grant::InstallWebhookContext>> {
        self.grants.install_webhook_context(tenant, provider).await
    }

    /// This organization's connection to `provider`, or nothing.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and an envelope that would not
    /// open — see [`crate::grant::Grants::connection`].
    pub async fn connection(
        &self,
        tenant: &Uuid7,
        provider: Provider,
    ) -> Result<Option<Connection>> {
        self.grants.connection(tenant, provider).await
    }

    /// The bot this organization's grant for `provider` speaks as.
    ///
    /// # Errors
    /// As [`crate::grant::Grants::bot_identity`].
    pub async fn bot_identity(
        &self,
        tenant: &Uuid7,
        provider: Provider,
    ) -> Result<Option<crate::grant::BotIdentity>> {
        self.grants.bot_identity(tenant, provider).await
    }

    /// Every published app by id, with what this deployment and this organization
    /// hold.
    ///
    /// A retired app is listed only where this organization still holds a
    /// connection to it, which it can use and let go of but not make again.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub async fn catalogue(
        &self,
        admin: Option<&Uuid7>,
        tenant: &Uuid7,
    ) -> Result<Vec<Catalogued>> {
        let mut connection = self.database.acquire().await?;
        let apps = McpServers::apps_on(&mut connection).await?;
        let providers: Vec<Provider> = apps.iter().map(|app| app.provider()).collect();
        let configured = self
            .app
            .provisioned_on(&mut connection, admin, &providers)
            .await?;
        let connected = self
            .grants
            .connections_on(&mut connection, tenant, &providers)
            .await?;
        drop(connection);
        Ok(rows(&apps, &configured, &connected))
    }

    /// Published apps with this organization's landed connections alongside all
    /// configured MCP servers, read on one connection without checking platform
    /// app provisioning.
    ///
    /// Returns `(catalogue, mcp_servers)` where each [`Catalogued`] row leaves
    /// `configured: false` because fleet access listing reports what the
    /// organization holds rather than whether the deployment can start new
    /// connects. Hosted MCP slugs are derived from the single `app.mcp_servers`
    /// read rather than querying the table a second time.
    ///
    /// # Errors
    /// Reports a datastore that would not answer or an unreadable connection
    /// envelope.
    pub async fn access_inventory(
        &self,
        tenant: &Uuid7,
    ) -> Result<(Vec<Catalogued>, Vec<McpServerRecord>)> {
        let mut connection = self.database.acquire().await?;
        let apps = McpServers::apps_on(&mut connection).await?;
        let mcp_servers = McpServers::list_on(&mut connection, tenant).await?;
        let providers: Vec<Provider> = apps.iter().map(|app| app.provider()).collect();
        let hosted_mcp = hosted_mcp_slugs(&apps, &mcp_servers);
        let connected = self
            .grants
            .connections_with_hosted_on(&mut connection, tenant, &providers, &hosted_mcp)
            .await?;
        drop(connection);
        Ok((rows(&apps, &BTreeSet::new(), &connected), mcp_servers))
    }

    /// Forgets this organization's connection to `provider`.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and a vault that refused the
    /// delete — see [`crate::grant::Grants::forget`].
    pub async fn forget(&self, tenant: &Uuid7, provider: Provider) -> Result<Forgotten> {
        self.grants.forget(tenant, provider).await
    }
}

/// Hosted MCP app slugs held by `servers`, matching the join in
/// `select_hosted_mcp_servers.sql` (`secret_name = slug` and
/// `endpoint_url = app.hosted.resource`).
fn hosted_mcp_slugs(apps: &[&'static App], servers: &[McpServerRecord]) -> BTreeSet<String> {
    let resources: BTreeMap<&str, &str> = apps
        .iter()
        .filter_map(|app| {
            app.hosted()
                .map(|hosted| (app.id.as_str(), hosted.resource.as_str()))
        })
        .collect();
    servers
        .iter()
        .filter(|server| {
            server.secret_name.as_deref() == Some(server.slug.as_str())
                && resources.get(server.slug.as_str()) == Some(&server.endpoint_url.as_str())
        })
        .map(|server| server.slug.clone())
        .collect()
}

/// The catalogue, joined from deployment names and workspace connections.
///
/// Lifted out of the read so the join is provable without a datastore: the
/// interesting part is that a provider in neither set still LISTS, and pinning
/// that through a vault would need two workspaces and a seeded row.
fn rows(
    apps: &[&'static App],
    configured: &BTreeSet<Provider>,
    connected: &BTreeMap<Provider, Connection>,
) -> Vec<Catalogued> {
    apps.iter()
        .copied()
        .map(|app| {
            let held = connected.get(&app.provider());
            Catalogued {
                app,
                configured: !app.retired && configured.contains(&app.provider()),
                connected: held.is_some(),
                label: held.and_then(|connection| connection.label.clone()),
            }
        })
        .filter(|row| row.connected || !row.app.retired)
        .collect()
}

#[cfg(test)]
#[path = "connection_tests.rs"]
mod tests;
