//! What a run authorises a mint to reach.
//!
//! A mint checks live `fleet.access_restrictions` at the moment of the call:
//! restricting a connected app stops the next mint immediately, while
//! unrestricted workspace apps mint directly sized to the run's execution mode
//! (`read_only` vs full).

use std::collections::BTreeSet;

use af_core::id::Uuid7;

use crate::error::{Result, query};
use crate::policy::access::Restrictions;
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
        let mut connection = self.pool().acquire().await?;
        let found: Option<MintScopeRow> = sqlx::query_as(sql::run::SELECT_RUN_SCOPE_FOR_MINT)
            .bind(run_id)
            .bind(runner_id)
            .bind(sql::RUN_STATUS_ACTIVE)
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
        let (workspace_id, tenant_id, fleet_id, read_only) =
            (row.workspace_id, row.tenant_id, row.fleet_id, row.read_only);
        let restrictions = Restrictions::read_on(&mut connection, &fleet_id).await?;
        Ok(Some(MintScope {
            workspace_id,
            tenant_id,
            fleet_id,
            read_only,
            vault_restrictions: restrictions.into_vault(),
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
        sqlx::query_scalar(sql::run::SELECT_CONNECTOR_INSTALL_HELD)
            .bind(provider)
            .bind(account)
            .bind(workspace)
            .fetch_one(connection)
            .await
            .map_err(query(CONTEXT_INSTALL_HELD))
    }

    pub(crate) async fn hold_install_on(
        connection: &mut sqlx::PgConnection,
        workspace: &Uuid7,
        account: &str,
    ) -> Result<bool> {
        Ok(
            sqlx::query_scalar::<_, String>(include_str!("sql/run/hold_connector_install.sql"))
                .bind("github")
                .bind(account)
                .bind(workspace)
                .fetch_optional(connection)
                .await
                .map_err(query(CONTEXT_INSTALL_HELD))?
                .is_some(),
        )
    }
}
