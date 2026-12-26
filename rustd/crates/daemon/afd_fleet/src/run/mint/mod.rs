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

use af_core::id::Uuid7;
use af_wire::credentials::MintCredentialRequest;
use afd_api_wire::access::namespace;
use afd_credential::credential::GithubAccess;
use afd_credential::credential::outcome::Minted;
use jiff::Timestamp;

use crate::error::{Result, run_not_found};
use crate::policy::access::is_restricted_on;
use crate::run::pull::RunService;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Runner,
    DurableTaskRead,
    DurableTaskPublish { anew: bool },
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
    }

    /// A credential that publishes. `anew` leaves the one held aside, for a
    /// permission an owner may have given since it was made.
    pub(crate) async fn mint_durable_task_publisher(
        &self,
        runner_id: &Uuid7,
        request: &MintCredentialRequest<'_>,
        now: Timestamp,
        anew: bool,
    ) -> Result<Minted> {
        self.mint_for(
            runner_id,
            request,
            now,
            Purpose::DurableTaskPublish { anew },
        )
        .await
    }

    pub(crate) async fn mint_durable_task_reader(
        &self,
        runner_id: &Uuid7,
        request: &MintCredentialRequest<'_>,
        now: Timestamp,
    ) -> Result<Minted> {
        self.mint_for(runner_id, request, now, Purpose::DurableTaskRead)
            .await
    }

    pub(crate) async fn mint_durable_task_reader_for_scope(
        &self,
        scope: &crate::durable_task::DurableTaskScope,
        now: Timestamp,
    ) -> Result<Minted> {
        let mut conn = self.runs.pool().acquire().await?;
        let restricted =
            is_restricted_on(&mut conn, &scope.fleet_id, namespace::VAULT, "github").await?;
        if restricted {
            return Err(crate::durable_task::DurableTaskRefusal::InvalidTarget.into());
        }
        let tenant_id: Uuid7 =
            sqlx::query_scalar(include_str!("../sql/run/select_workspace_tenant.sql"))
                .bind(&scope.workspace_id)
                .fetch_optional(&mut *conn)
                .await
                .map_err(crate::error::query(
                    "resolve workspace tenant for task mint",
                ))?
                .ok_or(crate::durable_task::DurableTaskRefusal::InvalidTarget)?;
        drop(conn);
        let mint_scope = crate::run::scope::MintScope {
            workspace_id: scope.workspace_id.clone(),
            tenant_id,
            fleet_id: scope.fleet_id.clone(),
            read_only: true,
            vault_restrictions: std::collections::BTreeSet::new(),
        };
        self.mint_scoped(&mint_scope, "github", GithubAccess::ReadOnly, now, false)
            .await
    }

    async fn mint_for(
        &self,
        runner_id: &Uuid7,
        request: &MintCredentialRequest<'_>,
        now: Timestamp,
        purpose: Purpose,
    ) -> Result<Minted> {
        let scope = self
            .runs
            .mint_scope(
                runner_id,
                &crate::error::wire_run(&request.run_id)?,
                request.fencing_token,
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

mod admission;
pub(in crate::run) mod claim;

#[cfg(test)]
mod tests;
