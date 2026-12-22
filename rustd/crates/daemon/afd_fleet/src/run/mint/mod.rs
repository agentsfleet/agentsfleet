//! The mint verb: a sandboxed child asks for a credential, mid-run.
//!
//! Every step below exists and is proven on its own — the run scope, the
//! standing grant, the write gate, the vault, the broker. What is here is the
//! ORDER, and the order is the security property:
//!
//! 1. **The run is resolved first**, and it is what says which workspace this
//!    is. The wire carries no workspace at all, so a prompt-injected child has
//!    nothing to forge.
//! 2. **The standing grant, then the write gate** — both before the vault is
//!    opened, so a request nobody approved never touches credential bytes.
//! 3. **The handle is held to what the workspace connected** — the name it
//!    was asked for, and for a GitHub App the installation's routing row
//!    (`claim`). The handle is bytes the workspace wrote; the row is what the
//!    connect flow wrote once the provider proved access.
//! 4. **The exchange last**, holding no datastore connection, because a vendor
//!    round trip must not occupy a pooled connection.
//!
//! Reversing any pair weakens it. Reading the handle before the grant leaks
//! whether an integration is connected to a fleet not permitted to use it;
//! checking the write gate after the mint means a token was minted for a reach
//! no human approved, and discarding it afterwards is not the same thing.
//! Exchanging before the ownership read mints another workspace's installation
//! token for whoever typed its id.
//!
//! # Every refusal is an error, not an `Ok`
//!
//! The run verb answers its refusals as ordinary no-work replies, because a
//! polling runner's only move is to wait. This verb is the opposite: a child is
//! blocked on an answer, and each refusal has a different remedy — reconnect
//! the integration, wait for a human, re-raise a card, retry shortly. So each
//! is a typed error carrying its own registry code, exactly as `renew`'s are.
//!
//! # The residual race, stated
//!
//! The run is validated before the exchange and the exchange holds no lock on
//! it, so a run expiring mid-exchange can still be handed the token it asked
//! for. It is bounded to one request, and a re-check afterwards could only
//! WITHHOLD a credential the vendor has already issued — the upstream token
//! exists either way.
//!
//! The installation's routing row is read the same way: before the exchange,
//! holding no lock. A Disconnect that lands between the read and the exchange
//! still sees one token issued — the same one-request bound, and the same
//! reason a later re-check would buy nothing.

use af_core::id::Uuid7;
use af_wire::credentials::MintCredentialRequest;
use jiff::Timestamp;

use crate::error::{Result, run_not_found};
use crate::run::pull::RunService;
use afd_credential::credential::outcome::Minted;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Runner,
    DurableTaskRead,
    DurableTaskPublish,
}

impl RunService {
    /// Mints one short-lived credential for the child behind `runner_id`.
    ///
    /// # Errors
    /// Refuses a run that is not this runner's or is no longer live, a fleet
    /// with no approved grant, a write mint with no usable approval, an
    /// integration this workspace has not connected, and every way an exchange
    /// can fail to produce a credential — each with its own registry code.
    pub async fn mint(
        &self,
        runner_id: &Uuid7,
        request: &MintCredentialRequest<'_>,
        now: Timestamp,
    ) -> Result<Minted> {
        self.mint_for(runner_id, request, now, Purpose::Runner, None)
            .await
    }

    pub(crate) async fn mint_durable_task_publisher(
        &self,
        runner_id: &Uuid7,
        request: &MintCredentialRequest<'_>,
        now: Timestamp,
    ) -> Result<Minted> {
        self.mint_for(runner_id, request, now, Purpose::DurableTaskPublish, None)
            .await
    }

    pub(crate) async fn mint_durable_task_reader(
        &self,
        runner_id: &Uuid7,
        request: &MintCredentialRequest<'_>,
        now: Timestamp,
        repository: &str,
    ) -> Result<Minted> {
        self.mint_for(
            runner_id,
            request,
            now,
            Purpose::DurableTaskRead,
            Some(repository),
        )
        .await
    }

    pub(crate) async fn mint_durable_task_reader_for_scope(
        &self,
        scope: &crate::durable_task::DurableTaskScope,
        approved: &crate::policy::approved::Approved,
        repository: &str,
        now: Timestamp,
    ) -> Result<Minted> {
        let integrations = approved
            .names()
            .into_iter()
            .filter(|name| approved.holds(name, afd_api_wire::grant::grant_type::INTEGRATION))
            .map(str::to_owned)
            .collect();
        let binding = approved
            .repository_binding()
            .ok()
            .flatten()
            .and_then(|binding| binding.read_repository(repository))
            .ok_or(crate::durable_task::DurableTaskRefusal::InvalidTarget)?;
        let mint_scope = crate::run::scope::MintScope {
            workspace_id: scope.workspace_id.clone(),
            fleet_id: scope.fleet_id.clone(),
            turn_id: Box::from(""),
            tasked: true,
            read_only: false,
            binding: Some(binding),
            integrations,
            revoked: std::collections::BTreeSet::new(),
        };
        self.mint_scoped(&mint_scope, "github", now).await
    }

    async fn mint_for(
        &self,
        runner_id: &Uuid7,
        request: &MintCredentialRequest<'_>,
        now: Timestamp,
        purpose: Purpose,
        repository: Option<&str>,
    ) -> Result<Minted> {
        let mut scope = self
            .runs
            .mint_scope(
                runner_id,
                &crate::error::wire_run(&request.run_id)?,
                request.fencing_token,
            )
            .await?
            .ok_or_else(run_not_found)?;
        if purpose == Purpose::Runner {
            self.admit_workspace_default(&mut scope, &request.integration)?;
        }
        if purpose == Purpose::DurableTaskPublish
            && !scope
                .binding
                .as_ref()
                .is_some_and(|binding| binding.access() == af_fleet_runtime::config::Access::Write)
        {
            return Err(crate::durable_task::DurableTaskRefusal::InvalidTarget.into());
        }
        self.narrow_mint_binding(&mut scope, &request.integration, purpose, repository)?;
        self.mint_scoped(&scope, &request.integration, now).await
    }

    /// A run mints explicit fleet grants AND non-revoked workspace-connected
    /// unscoped integrations (`Scope::None`); `handle()` enforces `Kind::Connection`.
    fn admit_workspace_default(
        &self,
        scope: &mut crate::run::scope::MintScope,
        integration: &str,
    ) -> Result<()> {
        if scope
            .integrations
            .iter()
            .any(|name| name.as_str() == integration)
        {
            return Ok(());
        }
        let workspace_default = !scope.revoked.contains(integration)
            && self
                .broker
                .connectors()
                .resolve(integration)
                .is_some_and(|connector| connector.scope() == afd_credential::secrets::Scope::None);
        if workspace_default {
            scope.integrations.push(integration.to_owned());
            Ok(())
        } else {
            Err(crate::error::grant_required())
        }
    }

    fn narrow_mint_binding(
        &self,
        scope: &mut crate::run::scope::MintScope,
        integration: &str,
        purpose: Purpose,
        repository: Option<&str>,
    ) -> Result<()> {
        if purpose == Purpose::DurableTaskRead {
            scope.binding = Some(
                scope
                    .binding
                    .as_ref()
                    .and_then(|binding| {
                        let repository = repository?;
                        binding.read_repository(repository)
                    })
                    .ok_or(crate::durable_task::DurableTaskRefusal::InvalidTarget)?,
            );
        } else if purpose == Purpose::Runner
            && (scope.tasked || scope.read_only)
            && self
                .broker
                .connectors()
                .resolve(integration)
                .is_some_and(|connector| {
                    connector.scope() == afd_credential::secrets::Scope::Repositories
                })
        {
            scope.binding = scope
                .binding
                .as_ref()
                .map(af_fleet_runtime::config::RepositoryBinding::read_only);
        }
        Ok(())
    }
}

mod admission;
pub(in crate::run) mod claim;

#[cfg(test)]
mod tests;
