//! The mint verb: a sandboxed child asks for a credential, mid-run.
//!
//! Order of checks:
//! 1. **Run scope first** — workspace and fleet come from the proven live run.
//! 2. **Per-fleet restriction check** — before touching the vault, refuse any
//!    integration present in `fleet.access_restrictions` with `UZ-ACCESS-001`.
//! 3. **Handle & installation ownership** — verify `Kind::Connection` and (for
//!    GitHub App) `holds_install` for this workspace.
//! 4. **Exchange last** — sized to run mode (`ReadOnly` for read-only subagents
//!    and `DurableTaskRead`; `Full` for normal runs and `DurableTaskPublish`),
//!    holding no datastore connection across HTTP.

use std::collections::BTreeSet;

use af_core::id::Uuid7;
use af_wire::credentials::MintCredentialRequest;
use afd_api_wire::access::namespace;
use afd_app::Provider;
use afd_credential::credential::GithubAccess;
use afd_credential::credential::outcome::Minted;
use afd_credential::secrets::app::Exchange;
use jiff::Timestamp;

use self::claim::Claim;
use crate::error::{Result, run_not_found};
use crate::run::pull::RunService;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Runner,
    DurableTaskRead,
    DurableTaskPublish { anew: bool },
}

#[derive(sqlx::FromRow)]
struct ScopeGithubMintRow {
    tenant_id: Uuid7,
    restricted: bool,
    held_accounts: Vec<String>,
}

impl RunService {
    /// Mints one short-lived credential for the child behind `runner_id`.
    ///
    /// # Errors
    /// Refuses an unknown/stale run, a restricted integration (`UZ-ACCESS-001`),
    /// an unconnected integration, or an upstream exchange failure.
    pub async fn mint(
        &self,
        runner_id: &Uuid7,
        request: &MintCredentialRequest<'_>,
        now: Timestamp,
    ) -> Result<Minted> {
        self.mint_for(runner_id, request, now, Purpose::Runner)
            .await
            .map(|(minted, _claim)| minted)
    }

    /// A credential that publishes, paired with its proven GitHub App
    /// installation id. `anew` leaves the one held aside, for a permission an
    /// owner may have given since it was made.
    pub(crate) async fn mint_durable_task_publisher(
        &self,
        runner_id: &Uuid7,
        request: &MintCredentialRequest<'_>,
        now: Timestamp,
        anew: bool,
    ) -> Result<(Minted, u64)> {
        let minted = self
            .mint_for(
                runner_id,
                request,
                now,
                Purpose::DurableTaskPublish { anew },
            )
            .await?;
        require_github_installation(minted)
    }

    pub(crate) async fn mint_durable_task_reader(
        &self,
        runner_id: &Uuid7,
        request: &MintCredentialRequest<'_>,
        now: Timestamp,
    ) -> Result<(Minted, u64)> {
        let minted = self
            .mint_for(runner_id, request, now, Purpose::DurableTaskRead)
            .await?;
        require_github_installation(minted)
    }

    pub(crate) async fn mint_durable_task_reader_for_scope(
        &self,
        scope: &crate::durable_task::DurableTaskScope,
        now: Timestamp,
    ) -> Result<(Minted, u64)> {
        let row: ScopeGithubMintRow = {
            let mut conn = self.runs.pool().acquire().await?;
            sqlx::query_as(include_str!("../sql/run/select_scope_github_mint.sql"))
                .bind(&scope.workspace_id)
                .bind(&scope.fleet_id)
                .bind(namespace::VAULT)
                .bind(Provider::GitHub.id())
                .fetch_optional(&mut *conn)
                .await
                .map_err(crate::error::query(
                    "resolve workspace scope for task GitHub mint",
                ))?
                .ok_or(crate::durable_task::DurableTaskRefusal::InvalidTarget)?
        };
        if row.restricted {
            return Err(crate::durable_task::DurableTaskRefusal::InvalidTarget.into());
        }
        let mint_scope = crate::run::scope::MintScope {
            workspace_id: scope.workspace_id.clone(),
            tenant_id: row.tenant_id,
            fleet_id: scope.fleet_id.clone(),
            read_only: true,
            vault_restrictions: BTreeSet::new(),
            held_accounts: Some((Provider::GitHub, row.held_accounts.into_iter().collect())),
        };
        let minted = self
            .mint_scoped(
                &mint_scope,
                Provider::GitHub.id(),
                GithubAccess::ReadOnly,
                now,
                false,
            )
            .await?;
        require_github_installation(minted)
    }

    async fn mint_for(
        &self,
        runner_id: &Uuid7,
        request: &MintCredentialRequest<'_>,
        now: Timestamp,
        purpose: Purpose,
    ) -> Result<(Minted, Claim)> {
        let prefetch_provider = self
            .broker
            .apps()
            .resolve(&request.app)
            .filter(|cred| matches!(cred.exchange(), Exchange::GithubApp))
            .and_then(|cred| Provider::parse(cred.name()));
        let scope = self
            .runs
            .mint_scope_for_app(
                runner_id,
                &crate::error::wire_run(&request.run_id)?,
                request.fencing_token,
                prefetch_provider,
            )
            .await?
            .ok_or_else(run_not_found)?;
        if matches!(
            purpose,
            Purpose::DurableTaskRead | Purpose::DurableTaskPublish { .. }
        ) && scope.vault_restrictions.contains(request.app.as_ref())
        {
            return Err(crate::durable_task::DurableTaskRefusal::InvalidTarget.into());
        }
        let github_access = match purpose {
            Purpose::DurableTaskRead => GithubAccess::ReadOnly,
            Purpose::DurableTaskPublish { .. } => GithubAccess::Full,
            Purpose::Runner => {
                if scope.read_only {
                    GithubAccess::ReadOnly
                } else {
                    GithubAccess::Full
                }
            }
        };
        let anew = purpose == Purpose::DurableTaskPublish { anew: true };
        self.mint_scoped(&scope, &request.app, github_access, now, anew)
            .await
    }
}

/// Durable-task GitHub sessions require a proven GitHub App installation claim;
/// a static token filed under `"github"` (`Claim::Unowned`) is refused rather
/// than trusted as an installation authority.
pub(super) fn require_github_installation(
    (minted, admitted): (Minted, Claim),
) -> Result<(Minted, u64)> {
    match admitted {
        Claim::Installation {
            provider: Provider::GitHub,
            id,
        } => Ok((minted, id)),
        Claim::Unowned | Claim::Installation { .. } => {
            Err(crate::durable_task::DurableTaskRefusal::InvalidTarget.into())
        }
    }
}

mod admission;
pub(in crate::run) mod claim;

#[cfg(test)]
mod tests;
