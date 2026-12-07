//! Native GitHub access shares the run's grants, binding and credential mint.

#[cfg(test)]
mod double;
mod http;
mod preflight;
mod publish;
pub(in crate::durable_task) mod status;
mod tree;
mod types;

use super::DurableTaskRun;
use crate::{Result, run::RunService};
use af_core::clock;
use af_wire::credentials::MintCredentialRequest;
use std::borrow::Cow;

pub use http::GithubHttpLimits;
pub(in crate::durable_task) use http::Reader;
pub(in crate::durable_task) use preflight::LiveHead;
pub(super) use publish::Reconciled;
pub(super) use types::BoundPr;
pub(in crate::durable_task) use types::StoredTarget;

/// Trusted publisher transport; credentials never reach the coding model.
#[derive(Debug, Clone)]
pub struct Github {
    plane: RunService,
    client: reqwest::Client,
    limits: GithubHttpLimits,
}

impl Github {
    pub(super) async fn hold_authority(
        connection: &mut sqlx::PgConnection,
        scope: &super::DurableTaskScope,
        installation: u64,
    ) -> Result<()> {
        if !afd_gate::policy::approved::hold_approved_on(
            connection,
            &scope.fleet_id,
            "github",
            afd_api_wire::grant::grant_type::INTEGRATION,
        )
        .await?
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
    pub fn new(plane: RunService, client: reqwest::Client) -> Self {
        Self {
            plane,
            client,
            limits: GithubHttpLimits::default(),
        }
    }

    /// Replaces the GitHub REST timeout, rate-limit fallback cooldown, and response cap.
    #[must_use]
    pub const fn with_limits(mut self, limits: GithubHttpLimits) -> Self {
        self.limits = limits;
        self
    }

    pub(super) async fn session(&self, run: DurableTaskRun<'_>) -> Result<http::Session<'_>> {
        self.session_with(run, None).await
    }

    /// A read session from a credential an earlier read kept.
    pub(super) fn resumed_read(&self, reader: Reader) -> http::Session<'_> {
        http::Session::resumed(&self.client, reader, self.limits)
    }

    pub(super) async fn read_session(
        &self,
        run: DurableTaskRun<'_>,
        repository: &str,
    ) -> Result<http::Session<'_>> {
        self.session_with(run, Some(repository)).await
    }

    /// Mints a read-only GitHub session for a `ready` task before run issuance.
    pub(super) async fn read_session_for_scope(
        &self,
        scope: &super::DurableTaskScope,
        approved: &afd_gate::policy::approved::Approved,
        repository: &str,
    ) -> Result<http::Session<'_>> {
        let credential = self
            .plane
            .mint_durable_task_reader_for_scope(scope, approved, repository, clock::now())
            .await?;
        let installation = self.workspace_installation(&scope.workspace_id).await?;
        Ok(
            http::Session::new(&self.client, credential, installation, true)
                .with_limits(self.limits),
        )
    }

    async fn session_with(
        &self,
        run: DurableTaskRun<'_>,
        repository: Option<&str>,
    ) -> Result<http::Session<'_>> {
        let request = MintCredentialRequest {
            run_id: Cow::Borrowed(run.run_id.as_str()),
            integration: Cow::Borrowed("github"),
            scope: None,
        };
        let credential = if let Some(repository) = repository {
            self.plane
                .mint_durable_task_reader(run.runner_id, &request, clock::now(), repository)
                .await?
        } else {
            self.plane
                .mint_durable_task_publisher(run.runner_id, &request, clock::now())
                .await?
        };
        let scope = self
            .plane
            .runs
            .mint_scope(run.runner_id, run.run_id)
            .await?
            .ok_or(super::DurableTaskRefusal::StaleState)?;
        let installation = self.workspace_installation(&scope.workspace_id).await?;
        Ok(
            http::Session::new(&self.client, credential, installation, repository.is_some())
                .with_limits(self.limits),
        )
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
