//! What a run authorises a mint to reach.
//!
//! A mint checks live `fleet.access_restrictions` at the moment of the call:
//! restricting a connected app stops the next mint immediately, while
//! unrestricted workspace apps mint directly sized to the run's execution mode
//! (`read_only` vs full).

use std::collections::BTreeSet;

use af_core::id::Uuid7;
use afd_api_wire::access::namespace;
use afd_app::Provider;

use crate::error::{Result, query};
use crate::run::sql;
use crate::run::store::Runs;

const CONTEXT_SCOPE: &str = "run mint scope";
const CONTEXT_INSTALL_HELD: &str = "run mint installation owner";

/// Everything the mint reads out of the run it was handed.
#[derive(Debug, Clone)]
pub struct MintScope {
    /// Owning workspace.
    pub workspace_id: Uuid7,
    /// Owning organization whose connector vault is opened. Derived here, never taken from the wire.
    pub tenant_id: Uuid7,
    /// Whose restrictions are checked.
    pub fleet_id: Uuid7,
    /// Whether this run stays read-only on GitHub (durable task, read-only
    /// subagent, or any child below one).
    pub read_only: bool,
    /// Vault resource names explicitly restricted on this fleet.
    pub(crate) vault_restrictions: BTreeSet<String>,
    /// Prefetched `(provider, external_account_ids)` held by `tenant_id` in
    /// `app.connections`, populated when the requested connector uses an App
    /// installation exchange.
    pub(crate) held_accounts: Option<(Provider, BTreeSet<String>)>,
}

#[derive(sqlx::FromRow)]
struct MintScopeRow {
    workspace_id: Uuid7,
    tenant_id: Uuid7,
    fleet_id: Uuid7,
    read_only: bool,
    run_fence: i64,
    live_fence: i64,
    attempt_matches: bool,
    live: bool,
    vault_restrictions: Vec<String>,
    held_accounts: Vec<String>,
}

impl Runs {
    /// The scope `run_id` authorises, for the runner and `fencing_token` presenting it.
    ///
    /// # Errors
    /// Reports a stale fencing token or a datastore failure.
    pub async fn mint_scope(
        &self,
        runner_id: &Uuid7,
        run_id: &Uuid7,
        fencing_token: u64,
    ) -> Result<Option<MintScope>> {
        self.mint_scope_for_app(runner_id, run_id, fencing_token, None)
            .await
    }

    /// As [`Self::mint_scope`], optionally prefetching `tenant_id`'s held
    /// `app.connections` external account identifiers for `provider` in the
    /// same query.
    pub(crate) async fn mint_scope_for_app(
        &self,
        runner_id: &Uuid7,
        run_id: &Uuid7,
        fencing_token: u64,
        provider: Option<Provider>,
    ) -> Result<Option<MintScope>> {
        let mut connection = self.pool().acquire().await?;
        let found: Option<MintScopeRow> = sqlx::query_as(sql::run::SELECT_RUN_SCOPE_FOR_MINT)
            .bind(run_id)
            .bind(runner_id)
            .bind(sql::RUN_STATUS_ACTIVE)
            .bind(namespace::VAULT)
            .bind(provider.map(Provider::id))
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_SCOPE))?;
        let Some(row) = found else {
            return Ok(None);
        };
        let Ok(presented) = i64::try_from(fencing_token) else {
            return Err(crate::error::stale_fence());
        };
        if presented != row.run_fence || row.live_fence > presented || !row.attempt_matches {
            return Err(crate::error::stale_fence());
        }
        if !row.live {
            return Ok(None);
        }
        let held_accounts = provider.map(|p| (p, row.held_accounts.into_iter().collect()));
        Ok(Some(MintScope {
            workspace_id: row.workspace_id,
            tenant_id: row.tenant_id,
            fleet_id: row.fleet_id,
            read_only: row.read_only,
            vault_restrictions: row.vault_restrictions.into_iter().collect(),
            held_accounts,
        }))
    }

    /// Whether `workspace` connected `provider`'s external account `account`.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn holds_install(
        &self,
        workspace: &Uuid7,
        provider: &str,
        account: &str,
    ) -> Result<bool> {
        let mut connection = self.pool().acquire().await?;
        Self::install_held_on(&mut connection, workspace, provider, account).await
    }

    /// As [`Self::holds_install`], on the caller's connection.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub(crate) async fn install_held_on(
        connection: &mut sqlx::PgConnection,
        workspace: &Uuid7,
        provider: &str,
        account: &str,
    ) -> Result<bool> {
        sqlx::query_scalar(sql::run::SELECT_APP_CONNECTION_HELD)
            .bind(provider)
            .bind(account)
            .bind(workspace)
            .fetch_one(connection)
            .await
            .map_err(query(CONTEXT_INSTALL_HELD))
    }
}
