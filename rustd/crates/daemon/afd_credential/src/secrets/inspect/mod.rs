//! Inspection extracts only connector identity; unrelated secret fields are skipped.

use af_core::id::Uuid7;
use afd_vault::{Generation, Vault};
use sqlx::PgConnection;

use crate::{
    error::{Result, query},
    secrets::{Connector, Connectors, Supply, connector::SLACK_INTEGRATION},
};

const SELECT_SLACK_INSTALL: &str = include_str!("sql/select_slack_install.sql");

mod handle;
use handle::Handle;

/// Non-secret facts extracted from one declared credential under its row lock.
#[derive(Debug, Clone)]
pub struct CredentialInspection {
    /// Declared workspace name.
    pub name: String,
    /// Recognized connector, absent for an ordinary inline secret.
    pub integration: Option<String>,
    /// Existing runtime classification, using the daemon's connector registry.
    pub supply: Supply,
    /// Ciphertext-bound generation, without returning the ciphertext.
    pub resolution_version: String,
    /// Stored object and connector-name binding satisfy runtime admission rules.
    pub usable: bool,
    /// The stored object contains the nonempty signing field used by keyed ingress.
    pub webhook_usable: bool,
    /// The signing field parses as the Svix key used by ingress.
    pub svix_usable: bool,
    /// Public provider installation identity, never an access token.
    pub connection_id: Option<String>,
}

/// Inspects a bounded declared set on the caller's authorization transaction.
///
/// Missing names stay absent. Each envelope is opened under a share lock only
/// to classify its connector; token presence is checked in a zeroizing string,
/// never a value tree. The statement and the envelopes are
/// [`Vault::open_shared_on`]'s; the meaning is this crate's.
///
/// # Errors
/// Preserves query and envelope failures.
pub async fn inspect_on(
    vault: &Vault,
    connection: &mut PgConnection,
    workspace: &Uuid7,
    names: &[String],
    connectors: &dyn Connectors,
) -> Result<Vec<CredentialInspection>> {
    // Acquire `FOR SHARE` on `vault.secrets` before reading `connector.installs`
    // so lock ordering matches `Grants::land_for` and `Grants::forget`.
    let opened = vault.open_shared_on(connection, workspace, names).await?;
    let slack_team_id: Option<String> = if opened.iter().any(|g| g.name == SLACK_INTEGRATION) {
        sqlx::query_scalar(SELECT_SLACK_INSTALL)
            .bind(workspace)
            .bind(SLACK_INTEGRATION)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query("read Slack connector install"))?
    } else {
        None
    };
    Ok(opened
        .into_iter()
        .map(|generation| inspect_one(generation, connectors, slack_team_id.as_deref()))
        .collect())
}

fn inspect_one(
    opened: Generation,
    connectors: &dyn Connectors,
    slack_team_id: Option<&str>,
) -> CredentialInspection {
    let Generation {
        name,
        kind: _,
        plaintext,
        generation: resolution_version,
    } = opened;
    let handle = af_core::json::object_from_slice::<Handle<'_>>(plaintext.expose()).ok();
    let (integration, supply, connection_id, usable) = if name == SLACK_INTEGRATION {
        let team_id = slack_team_id.filter(|id| !id.is_empty());
        (
            team_id.map(|_| SLACK_INTEGRATION.to_owned()),
            Supply::Inline,
            team_id.map(str::to_owned),
            handle.as_ref().is_some_and(|h| h.slack_usable(team_id)),
        )
    } else {
        let connector = handle
            .as_ref()
            .and_then(Handle::integration)
            .and_then(|id| connectors.resolve(&id));
        let supply = connector.map_or(Supply::Inline, Connector::supply);
        let exchange = connector.map(Connector::exchange);
        (
            connector.map(|c| c.name().to_owned()),
            supply,
            handle.as_ref().and_then(Handle::connection_id),
            handle
                .as_ref()
                .is_some_and(|h| h.usable(&name, supply, exchange)),
        )
    };
    CredentialInspection {
        name,
        supply,
        usable,
        webhook_usable: handle.as_ref().is_some_and(Handle::webhook_usable),
        svix_usable: handle.as_ref().is_some_and(Handle::svix_usable),
        connection_id,
        integration,
        resolution_version,
    }
}
