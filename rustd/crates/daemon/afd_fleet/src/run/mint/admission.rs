//! Credential admission precedes handle access and exchange.

use af_core::error_code::{Coded as _, Logged};
use afd_credential::credential::GithubAccess;
use afd_credential::credential::broker::Ask;
use afd_credential::credential::outcome::{Minted, Outcome};
use afd_credential::secrets::connector::{Connector, Exchange};
use jiff::Timestamp;
use serde_json::Value;

use super::claim::{Claim, claim};
use crate::error::{
    Result, access_restricted, connector_mint_failed, connector_reconnect_required,
    github_mint_failed, github_reconnect_required, integration_not_connected, mint_unconfigured,
    vault_data_invalid,
};
use crate::run::{pull::RunService, scope::MintScope};

pub(super) const EVENT_REFRESH_ROTATED: &str = "refresh_rotated";
const EVENT_HANDLE_REFUSED: &str = "credential_handle_refused";

impl RunService {
    pub(super) async fn mint_scoped(
        &self,
        scope: &MintScope,
        integration: &str,
        github_access: GithubAccess,
        now: Timestamp,
        anew: bool,
    ) -> Result<Minted> {
        let connector = self.broker.connectors().resolve(integration);

        Self::admit_mint(scope, integration)?;

        let handle = self.handle(scope, integration).await?;
        self.admit_handle(scope, integration, &handle).await?;
        let ask = Ask {
            workspace_id: &scope.workspace_id,
            handle: &handle,
            github_access,
            now,
        };
        if anew {
            self.broker.forget(&ask).await;
        }
        let minted = accept(self.broker.mint(ask).await, connector)?;
        self.persist_rotation(scope, integration, &handle, &minted)
            .await;
        Ok(minted)
    }

    /// Refuses any integration that has an active restriction on this fleet
    /// before touching the workspace vault.
    fn admit_mint(scope: &MintScope, integration: &str) -> Result<()> {
        check_unrestricted(scope, integration)
    }

    async fn handle(&self, scope: &MintScope, integration: &str) -> Result<Value> {
        let opened = self
            .vault
            .find_with_kind(&scope.workspace_id, integration)
            .await?
            .ok_or_else(integration_not_connected)?;
        if opened.kind != afd_vault::Kind::Connection {
            return Err(integration_not_connected());
        }
        serde_json::from_slice(opened.bytes.expose()).map_err(|_shape| vault_data_invalid())
    }

    async fn admit_handle(
        &self,
        scope: &MintScope,
        integration: &str,
        handle: &Value,
    ) -> Result<()> {
        let held = match claim(self.broker.connectors(), integration, handle) {
            Ok(Claim::Unowned) => true,
            Ok(Claim::Installation { provider, id }) => {
                self.runs
                    .holds_install(&scope.workspace_id, provider.id(), &id.to_string())
                    .await?
            }
            Err(refusal) => return Err(refused(scope, integration, refusal)),
        };
        if held {
            Ok(())
        } else {
            Err(refused(scope, integration, github_reconnect_required()))
        }
    }

    pub(super) async fn persist_rotation(
        &self,
        scope: &MintScope,
        integration: &str,
        handle: &Value,
        minted: &Minted,
    ) {
        let Some(replacement) = minted.rotated_refresh_token.as_deref() else {
            return;
        };
        let Some(posted) = handle
            .get(af_core::credential::FIELD_REFRESH_TOKEN)
            .and_then(Value::as_str)
        else {
            return;
        };

        let workspace_id = scope.workspace_id.as_str();
        match afd_credential::secrets::rotate_refresh_token(
            &self.vault,
            &scope.workspace_id,
            integration,
            posted,
            replacement,
        )
        .await
        {
            Ok(outcome) => {
                let (event, message) = (
                    &EVENT_REFRESH_ROTATED,
                    format_args!("a rotated refresh token was written back"),
                );
                tracing::debug!(message, event, workspace_id, integration, ?outcome);
            }
            Err(failed) => {
                let Logged { error_code, reason } = failed.logged();
                let (event, message) = (
                    &EVENT_REFRESH_ROTATED,
                    format_args!("a rotated refresh token could not be written back"),
                );
                tracing::warn!(
                    message,
                    event,
                    workspace_id, // log-id-allowed: tenant triage for failed refresh rotation
                    integration,
                    error_code,
                    reason
                );
            }
        }
    }
}

fn refused(scope: &MintScope, integration: &str, refusal: crate::Error) -> crate::Error {
    let workspace_id = scope.workspace_id.as_str();
    let error_code = refusal.code().as_str();
    let (event, message) = (
        &EVENT_HANDLE_REFUSED,
        format_args!("a stored handle names a connection its workspace does not hold"),
    );
    tracing::warn!(
        message,
        event,
        error_code,
        workspace_id, // log-id-allowed: tenant triage for unowned connector handle
        integration
    );
    refusal
}

pub(super) fn check_unrestricted(scope: &MintScope, integration: &str) -> Result<()> {
    if scope.vault_restrictions.contains(integration) {
        return Err(access_restricted());
    }
    Ok(())
}

pub(super) fn accept(outcome: Outcome, connector: Option<&dyn Connector>) -> Result<Minted> {
    let is_github =
        connector.is_some_and(|connector| matches!(connector.exchange(), Exchange::GithubApp));
    match outcome {
        Outcome::Ok(minted) => Ok(minted),
        Outcome::UnknownIntegration => Err(integration_not_connected()),
        Outcome::Unconfigured => Err(mint_unconfigured()),
        Outcome::ReconnectRequired if is_github => Err(github_reconnect_required()),
        Outcome::ReconnectRequired => Err(connector_reconnect_required()),
        Outcome::MintFailed(_) if is_github => Err(github_mint_failed()),
        Outcome::MintFailed(_) => Err(connector_mint_failed()),
    }
}
