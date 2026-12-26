//! Native GitHub access shares workspace installation authority, per-fleet
//! restrictions, and run-mode credential minting.

#[cfg(test)]
mod double;
mod http;
mod preflight;
mod publish;
pub(in crate::durable_task) mod status;
mod tree;
mod types;

use std::borrow::Cow;

use af_core::clock;
use af_wire::{credentials::MintCredentialRequest, durable_task::DurableTaskEffectInput};
use afd_api_wire::access::namespace;

use super::DurableTaskRun;
use crate::{Result, policy::access::is_restricted_on, run::RunService};

pub(in crate::durable_task) use http::{Reader, Session};
pub(in crate::durable_task) use preflight::LiveHead;
pub(super) use publish::{Published, ReceiptIdentity, Reconciled};
pub(super) use types::BoundPr;
pub(in crate::durable_task) use types::StoredTarget;

/// What a session may do, and for one that publishes, whether GitHub makes its
/// credential `anew`.
#[derive(Clone, Copy)]
enum Access {
    Read,
    Publish { anew: bool },
}

/// Trusted publisher transport; credentials never reach the coding model.
#[derive(Debug, Clone)]
pub struct Github {
    plane: RunService,
    client: reqwest::Client,
}

impl Github {
    pub(super) async fn hold_authority(
        connection: &mut sqlx::PgConnection,
        scope: &super::DurableTaskScope,
        installation: u64,
    ) -> Result<()> {
        if is_restricted_on(connection, &scope.fleet_id, namespace::VAULT, "github").await?
            || !crate::run::Runs::hold_install_on(
                connection,
                &scope.workspace_id,
                &installation.to_string(),
            )
            .await?
        {
            return Err(super::DurableTaskRefusal::InvalidTarget.into());
        }
        Ok(())
    }

    /// Reuses the daemon's guarded client and current credential plane.
    #[must_use]
    pub const fn new(plane: RunService, client: reqwest::Client) -> Self {
        Self { plane, client }
    }

    /// A session that publishes `input`. When the credential held may not edit
    /// the workflow files `input` changes, GitHub is asked for another: an owner
    /// may have allowed it since.
    pub(super) async fn publisher(
        &self,
        run: DurableTaskRun<'_>,
        input: &DurableTaskEffectInput,
    ) -> Result<Session<'_>> {
        let held = self
            .session_with(run, Access::Publish { anew: false })
            .await?;
        if held.withheld(input).is_none() {
            return Ok(held);
        }
        self.session_with(run, Access::Publish { anew: true }).await
    }

    /// A read session from a credential an earlier read kept.
    pub(super) fn resumed_read(&self, reader: Reader) -> Session<'_> {
        Session::resumed(&self.client, reader)
    }

    pub(super) async fn read_session(&self, run: DurableTaskRun<'_>) -> Result<Session<'_>> {
        self.session_with(run, Access::Read).await
    }

    /// Mints a read-only GitHub session for a `ready` or `waiting` task.
    pub(super) async fn read_session_for_scope(
        &self,
        scope: &super::DurableTaskScope,
    ) -> Result<Session<'_>> {
        let credential = self
            .plane
            .mint_durable_task_reader_for_scope(scope, clock::now())
            .await?;
        let installation = self.workspace_installation(&scope.workspace_id).await?;
        Ok(Session::new(&self.client, credential, installation, true))
    }

    async fn session_with(&self, run: DurableTaskRun<'_>, access: Access) -> Result<Session<'_>> {
        let request = MintCredentialRequest {
            run_id: Cow::Borrowed(run.run_id.as_str()),
            fencing_token: run.fencing_token,
            integration: Cow::Borrowed("github"),
            scope: None,
        };
        let credential = match access {
            Access::Read => {
                self.plane
                    .mint_durable_task_reader(run.runner_id, &request, clock::now())
                    .await?
            }
            Access::Publish { anew } => {
                self.plane
                    .mint_durable_task_publisher(run.runner_id, &request, clock::now(), anew)
                    .await?
            }
        };
        let scope = self
            .plane
            .runs
            .mint_scope(run.runner_id, run.run_id, run.fencing_token)
            .await?
            .ok_or(super::DurableTaskRefusal::StaleState)?;
        let installation = self.workspace_installation(&scope.workspace_id).await?;
        Ok(Session::new(
            &self.client,
            credential,
            installation,
            matches!(access, Access::Read),
        ))
    }

    async fn workspace_installation(&self, workspace_id: &af_core::id::Uuid7) -> Result<u64> {
        let handle = self
            .plane
            .vault
            .find(workspace_id, "github")
            .await?
            .ok_or(super::DurableTaskRefusal::InvalidTarget)?;
        let handle: serde_json::Value =
            serde_json::from_slice(handle.expose()).map_err(af_core::json::Unreadable::from)?;
        let installation = afd_credential::credential::github::installation(&handle)
            .ok_or(super::DurableTaskRefusal::InvalidTarget)?;
        if !self
            .plane
            .runs
            .holds_install(workspace_id, "github", &installation.to_string())
            .await?
        {
            return Err(super::DurableTaskRefusal::InvalidTarget.into());
        }
        Ok(installation)
    }
}
