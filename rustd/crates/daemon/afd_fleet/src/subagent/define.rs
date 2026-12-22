//! Persisting reusable custom subagent roles in `loops.subagent_roles`.

use af_core::id::Uuid7;
use afd_db::Precondition as _;
use jiff::Timestamp;
use sqlx::Connection as _;

use crate::error::{Result, query, stale_fence};
use crate::run::Standing;
use crate::run::store::Runs;
use crate::run::write_fence::WriteFence;

use super::{LaneLineage, SubagentRefusal, sql};

const CONTEXT_DEFINE: &str = "define subagent role";
const UQ_SUBAGENT_ROLES_ROOT_NAME: &str = "uq_subagent_roles_root_name";

/// Validated input for `define_subagent`.
#[derive(Debug, Clone, Copy)]
pub struct NewSubagentRole<'a> {
    /// Caller-supplied operation/role identifier (`UUIDv7`).
    pub role_id: &'a Uuid7,
    /// Unique role name within the root conversation.
    pub name: &'a str,
    /// Role summary.
    pub description: &'a str,
    /// System prompt bound to invocations of this role.
    pub system_prompt: &'a str,
}

/// Stored custom subagent role returned to the caller.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefinedRole {
    /// Stored role `UUIDv7`.
    pub role_id: Uuid7,
    /// Registered role name.
    pub name: String,
}

impl Runs {
    /// Registers a reusable custom subagent role scoped to the caller's root
    /// conversation lane, under the run's write fence.
    ///
    /// # Errors
    /// Refuses stale fences (`409`), duplicate role names (`409 UZ-SUBAGENT-002`),
    /// and datastore errors.
    pub async fn define_subagent_role(
        &self,
        standing: &Standing,
        role: NewSubagentRole<'_>,
        guard: &WriteFence,
        _now: Timestamp,
    ) -> Result<DefinedRole> {
        let name = role.name.trim();
        let mut connection = self.pool().acquire().await?;
        let mut tx = connection.begin().await.map_err(query(CONTEXT_DEFINE))?;
        let Some(lineage): Option<LaneLineage> = sqlx::query_as(sql::LOAD_LANE_LINEAGE)
            .bind(&standing.lane_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(query(CONTEXT_DEFINE))?
        else {
            if !guard.holds(&mut tx).await.map_err(query(CONTEXT_DEFINE))? {
                return Err(stale_fence());
            }
            return Err(SubagentRefusal::LaneNotFound.into());
        };
        // Lock `fleet.fleets -> loops.threads` before `guard.holds` (`loops.runs FOR SHARE`)
        // to preserve the global lock DAG against fleet delete/archive.
        let root_ids = [lineage.root_thread_id.clone()];
        sqlx::query(sql::LOCK_LANES)
            .bind(&root_ids[..])
            .bind(&standing.fleet_id)
            .bind(&standing.workspace_id)
            .execute(&mut *tx)
            .await
            .map_err(query(CONTEXT_DEFINE))?;
        if !guard.holds(&mut tx).await.map_err(query(CONTEXT_DEFINE))? {
            return Err(stale_fence());
        }
        let inserted = sqlx::query_scalar::<_, Uuid7>(sql::INSERT_ROLE)
            .bind(role.role_id)
            .bind(&lineage.root_thread_id)
            .bind(name)
            .bind(role.description.trim())
            .bind(role.system_prompt.trim())
            .fetch_one(&mut *tx)
            .await;
        let role_id = match inserted {
            Ok(id) => id,
            Err(err) if afd_db::constraint::violates_unique(&err, UQ_SUBAGENT_ROLES_ROOT_NAME) => {
                return Err(SubagentRefusal::RoleExists.into());
            }
            Err(err) => return Err(query(CONTEXT_DEFINE)(err)),
        };
        tx.commit().await.map_err(query(CONTEXT_DEFINE))?;
        Ok(DefinedRole {
            role_id,
            name: name.to_owned(),
        })
    }
}
