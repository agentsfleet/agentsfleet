//! Credential admission precedes handle access and exchange.

use af_core::error_code::{Coded as _, Logged};
use afd_credential::credential::GithubAccess;
use afd_credential::credential::broker::Ask;
use afd_credential::credential::outcome::{Minted, Outcome};
use afd_credential::secrets::app::{AppCredential, Exchange};
use jiff::Timestamp;
use serde_json::Value;

use super::claim::{Claim, claim};
use crate::error::{
    Result, access_restricted, app_mint_failed, app_not_connected, app_reconnect_required,
    github_mint_failed, github_reconnect_required, mint_unconfigured, vault_data_invalid,
};
use crate::run::{pull::RunService, scope::MintScope};

pub(super) const EVENT_REFRESH_ROTATED: &str = "refresh_rotated";
const EVENT_HANDLE_REFUSED: &str = "credential_handle_refused";

impl RunService {
    pub(super) async fn mint_scoped(
        &self,
        scope: &MintScope,
        app: &str,
        github_access: GithubAccess,
        now: Timestamp,
        anew: bool,
    ) -> Result<(Minted, Claim)> {
        let credential = self.broker.apps().resolve(app);

        // Refuse a restricted app before opening the organization's vault.
        // Even reading the stored handle requires admission.
        check_unrestricted(scope, app)?;

        let handle = self.handle(scope, app).await?;
        let admitted = self.admit_handle(scope, app, &handle).await?;
        let ask = Ask {
            tenant_id: &scope.tenant_id,
            handle: &handle,
            github_access,
            now,
        };
        if anew {
            self.broker.forget(&ask).await;
        }
        let minted = accept(self.broker.mint(ask).await, credential)?;
        self.persist_rotation(scope, app, &handle, &minted).await;
        Ok((minted, admitted))
    }

    async fn handle(&self, scope: &MintScope, app: &str) -> Result<Value> {
        let opened = self
            .vault
            .tenant_load_with_kind(&scope.tenant_id, app)
            .await?
            .ok_or_else(app_not_connected)?;
        if opened.kind != afd_vault::Kind::Connection {
            return Err(app_not_connected());
        }
        serde_json::from_slice(opened.bytes.expose()).map_err(|_shape| vault_data_invalid())
    }

    async fn admit_handle(&self, scope: &MintScope, app: &str, handle: &Value) -> Result<Claim> {
        let parsed = match claim(self.broker.apps(), app, handle) {
            Ok(parsed) => parsed,
            Err(refusal) => return Err(refused(scope, app, refusal)),
        };
        let held = match parsed {
            Claim::Unowned => true,
            Claim::Installation { provider, id } => {
                let account = id.to_string();
                let prefetched =
                    scope
                        .held_accounts
                        .as_ref()
                        .is_some_and(|(prefetched, accounts)| {
                            *prefetched == provider && accounts.contains(&account)
                        });
                prefetched
                    || self
                        .runs
                        .holds_install(&scope.tenant_id, provider.id(), &account)
                        .await?
            }
        };
        if held {
            Ok(parsed)
        } else {
            Err(refused(scope, app, github_reconnect_required()))
        }
    }

    pub(super) async fn persist_rotation(
        &self,
        scope: &MintScope,
        app: &str,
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
            &scope.tenant_id,
            app,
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
                tracing::debug!(message, event, workspace_id, app, ?outcome);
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
                    app,
                    error_code,
                    reason
                );
            }
        }
    }
}

fn refused(scope: &MintScope, app: &str, refusal: crate::Error) -> crate::Error {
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
        workspace_id, // log-id-allowed: tenant triage for unowned app handle
        app
    );
    refusal
}

pub(super) fn check_unrestricted(scope: &MintScope, app: &str) -> Result<()> {
    if scope.vault_restrictions.contains(app) {
        return Err(access_restricted());
    }
    Ok(())
}

pub(super) fn accept(outcome: Outcome, credential: Option<&dyn AppCredential>) -> Result<Minted> {
    let is_github = credential.is_some_and(|cred| matches!(cred.exchange(), Exchange::GithubApp));
    match outcome {
        Outcome::Ok(minted) => Ok(minted),
        Outcome::UnknownApp => Err(app_not_connected()),
        Outcome::Unconfigured => Err(mint_unconfigured()),
        Outcome::ReconnectRequired if is_github => Err(github_reconnect_required()),
        Outcome::ReconnectRequired => Err(app_reconnect_required()),
        Outcome::MintFailed(_) if is_github => Err(github_mint_failed()),
        Outcome::MintFailed(_) => Err(app_mint_failed()),
    }
}
