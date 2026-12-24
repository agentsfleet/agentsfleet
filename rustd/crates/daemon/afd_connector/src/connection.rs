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
//! # Two independent storage reads answer the catalogue
//!
//! `configured` is a fact about the DEPLOYMENT and `connected` a fact about the
//! workspace, so the two come from two different vaults and neither depends on
//! the other. The app-name listing and a bounded batch of workspace handles run
//! concurrently. Only public labels leave the opened workspace handles.

use std::collections::{BTreeMap, BTreeSet};

use af_core::id::Uuid7;
use af_crypto::secret::SecretBytes;

use crate::connect::Connectors;
use crate::error::Result;
use crate::grant::{Connection, Forgotten};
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

impl Connectors {
    /// What `provider` signs its deliveries to this DEPLOYMENT with.
    ///
    /// Read from the admin workspace's `<provider>-app` bag rather than from a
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
    /// workspace's `<provider>-app` bag (used to verify Atlassian OAuth 2.0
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

    /// Reads the per-workspace manual Admin UI webhook signing secret for `provider`.
    ///
    /// # Errors
    /// Reports a datastore or vault error.
    pub async fn workspace_webhook_secret(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> Result<Option<SecretBytes>> {
        self.grants
            .workspace_webhook_secret(workspace, provider)
            .await
    }

    /// Reads public installation metadata (`external_account_id`, `webhook_id`,
    /// `api_domain`) for `workspace` and `provider`.
    ///
    /// # Errors
    /// Reports a datastore failure while querying `connector.installs`.
    pub async fn install_webhook_context(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> Result<Option<crate::grant::InstallWebhookContext>> {
        self.grants
            .install_webhook_context(workspace, provider)
            .await
    }

    /// This workspace's connection to `provider`, or nothing.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and an envelope that would not
    /// open — see [`crate::grant::Grants::connection`].
    pub async fn connection(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> Result<Option<Connection>> {
        self.grants.connection(workspace, provider).await
    }

    /// The bot this workspace's grant for `provider` speaks as.
    ///
    /// # Errors
    /// As [`crate::grant::Grants::bot_identity`].
    pub async fn bot_identity(
        &self,
        workspace: &Uuid7,
        provider: Provider,
    ) -> Result<Option<crate::grant::BotIdentity>> {
        self.grants.bot_identity(workspace, provider).await
    }

    /// Every published app by id, with what this deployment and this workspace
    /// hold.
    ///
    /// A retired app is listed only where this workspace still holds a
    /// connection to it, which it can use and let go of but not make again.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub async fn catalogue(
        &self,
        admin: Option<&Uuid7>,
        workspace: &Uuid7,
    ) -> Result<Vec<Catalogued>> {
        let apps = self.mcp().apps().await?;
        let providers: Vec<Provider> = apps.iter().map(|app| app.provider()).collect();
        let (configured, connected) = tokio::try_join!(
            self.app.provisioned(admin, &providers),
            self.grants.connections(workspace, &providers)
        )?;
        Ok(rows(&apps, &configured, &connected))
    }

    /// Forgets this workspace's connection to `provider`.
    ///
    /// # Errors
    /// Reports a datastore that would not answer and a vault that refused the
    /// delete — see [`crate::grant::Grants::forget`].
    pub async fn forget(&self, workspace: &Uuid7, provider: Provider) -> Result<Forgotten> {
        self.grants.forget(workspace, provider).await
    }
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
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
    )]

    use std::collections::{BTreeMap, BTreeSet};

    use serde_json::json;

    use super::rows;
    use crate::provider::Provider;
    use crate::registry::test_apps::{native_app, native_entry, read, with};
    use crate::{App, Connection};

    /// The rows of the six apps with code of their own.
    fn apps() -> Vec<&'static App> {
        Provider::ALL.iter().copied().map(native_app).collect()
    }

    /// Every published app lists, however little is held.
    ///
    /// The load-bearing case: a dashboard renders its cards from this and from
    /// no hard-coded list, so a catalogue that omitted the unconfigured
    /// providers would leave an operator with no card to discover them from —
    /// and no way to learn that connecting one needs a deployment change.
    #[test]
    fn a_deployment_holding_nothing_still_lists_every_app() {
        let none = BTreeSet::new();

        let catalogue = rows(&apps(), &none, &BTreeMap::new());

        assert_eq!(catalogue.len(), apps().len());
        assert!(
            catalogue
                .iter()
                .all(|row| !row.configured && !row.connected),
        );
    }

    /// The two columns are read from their own sets and do not bleed.
    ///
    /// `configured` is the deployment's fact and `connected` the workspace's,
    /// so a workspace that connected Slack must not make Jira's app look
    /// configured — and a configured app must not read as connected, which is
    /// the pairing a person acts on when they press Connect.
    #[test]
    fn the_configured_and_connected_columns_come_from_their_own_sets() {
        let configured = BTreeSet::from([Provider::Slack, Provider::Jira]);
        let connected = BTreeMap::from([(
            Provider::Slack,
            Connection {
                label: Some("Support".into()),
            },
        )]);

        let catalogue = rows(&apps(), &configured, &connected);
        let row = |provider| {
            catalogue
                .iter()
                .find(|row| row.app.provider() == provider)
                .expect("every app lists")
        };

        assert!(row(Provider::Slack).configured && row(Provider::Slack).connected);
        assert!(row(Provider::Jira).configured && !row(Provider::Jira).connected);
        assert!(!row(Provider::Linear).configured && !row(Provider::Linear).connected);
    }

    /// A connection whose app was later unconfigured still reads as connected.
    ///
    /// A real state rather than a contradiction: the grant is in the vault and
    /// the fleet can still spend it, and an operator who removed the app bag
    /// has broken RECONNECTING, not the existing connection. Collapsing the
    /// two columns into one would hide exactly that.
    #[test]
    fn a_grant_outlives_the_app_bag_it_was_minted_through() {
        let row = rows(
            &apps(),
            &BTreeSet::new(),
            &BTreeMap::from([(Provider::Zoho, Connection { label: None })]),
        )
        .into_iter()
        .find(|row| row.app.provider() == Provider::Zoho)
        .expect("every app lists");

        assert!(row.connected);
        assert!(!row.configured);
    }

    /// Retiring an app offers it to nobody and hides it from nobody who holds it.
    #[test]
    fn a_retired_app_lists_only_where_it_is_held_and_cannot_be_connected() {
        let entry = with(native_entry(Provider::Slack), &json!({"retired": true}));
        let retired = read(entry).expect("a retired app is still one");
        let configured = BTreeSet::from([Provider::Slack]);

        assert_eq!(rows(&[retired], &configured, &BTreeMap::new()), []);

        let held = BTreeMap::from([(Provider::Slack, Connection { label: None })]);
        let listed = rows(&[retired], &configured, &held);
        assert_eq!(listed.len(), 1);
        assert!(listed.iter().all(|row| row.connected && !row.configured));
    }
}
