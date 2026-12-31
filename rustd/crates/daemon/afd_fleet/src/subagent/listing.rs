//! A fleet's or a conversation's subagents, a page at a time, newest first.

use af_core::id::Uuid7;
use af_core::paging::{After, Walk, Walked};
use af_wire::subagent_verb::WorkspaceMode;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;

use super::{LaneLineage, RawSubagentRow, SubagentRefusal, sql};
use crate::error::{Result, query};
use crate::run::Standing;
use crate::run::store::Runs;

const CONTEXT_LIST: &str = "list subagents";

/// One subagent lane view returned by runner and tenant list operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentRow {
    /// Subagent lane `UUIDv7` (`conversation_id`).
    pub conversation_id: Uuid7,
    /// Direct parent lane `UUIDv7`.
    pub parent_lane_id: Uuid7,
    /// Per-invocation role label.
    pub role: String,
    /// Workspace isolation mode.
    pub workspace_mode: WorkspaceMode,
    /// Current lane status (`idle`, `assigning`, `running`, `completed`, `failed`, `cancelled`).
    pub status: String,
    /// Optional model override.
    pub model_override: Option<String>,
    /// Creation timestamp.
    pub created_at: Timestamp,
    /// Last update timestamp.
    pub updated_at: Timestamp,
}

/// Read-only tenant store for listing a fleet's subagent lanes without holding
/// a bus publisher.
#[derive(Debug, Clone)]
pub struct SubagentReads {
    database: afd_db::Db,
}

impl SubagentReads {
    /// Opens a read-only subagent view over `database`.
    #[must_use]
    pub const fn new(database: afd_db::Db) -> Self {
        Self { database }
    }

    /// One page of the subagent lanes a fleet in a workspace holds, newest
    /// first.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn list_fleet_subagents(
        &self,
        workspace_id: &Uuid7,
        fleet_id: &Uuid7,
        walk: &Walk,
    ) -> Result<Walked<SubagentRow>> {
        let mut connection = self.database.acquire().await?;
        let after = walk.after.as_ref();
        let rows: Vec<RawSubagentRow> = sqlx::query_as(sql::LIST_FLEET_SUBAGENTS)
            .bind(fleet_id)
            .bind(workspace_id)
            .bind(af_core::lane::lane_type::SUBAGENT)
            .bind(after.map(|after| after.at.to_sqlx()))
            .bind(after.map(|after| &after.id))
            .bind(i64::from(walk.limit) + 1)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_LIST))?;
        Ok(page_of(rows, walk))
    }
}

impl Runs {
    /// One page of the subagents in the caller's conversation tree, newest
    /// first.
    ///
    /// # Errors
    /// Reports a missing lane or datastore failure.
    pub async fn list_tree_subagents(
        &self,
        standing: &Standing,
        walk: &Walk,
    ) -> Result<Walked<SubagentRow>> {
        let after = walk.after.as_ref();
        let mut connection = self.pool().acquire().await?;
        let lineage: LaneLineage = sqlx::query_as(sql::LOAD_LANE_LINEAGE)
            .bind(&standing.lane_id)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_LIST))?
            .ok_or(SubagentRefusal::LaneNotFound)?;
        let rows: Vec<RawSubagentRow> = sqlx::query_as(sql::LIST_TREE_SUBAGENTS)
            .bind(&lineage.root_thread_id)
            .bind(&standing.fleet_id)
            .bind(&standing.workspace_id)
            .bind(af_core::lane::lane_type::SUBAGENT)
            .bind(after.map(|after| after.at.to_sqlx()))
            .bind(after.map(|after| &after.id))
            .bind(i64::from(walk.limit) + 1)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_LIST))?;
        Ok(page_of(rows, walk))
    }
}

/// The page in `rows`, which hold one more than it when another follows.
fn page_of(rows: Vec<RawSubagentRow>, walk: &Walk) -> Walked<SubagentRow> {
    let subagents = rows.into_iter().map(RawSubagentRow::into_row).collect();
    Walked::cut(subagents, walk.limit, |last: &SubagentRow| After {
        at: last.created_at,
        id: last.conversation_id.clone(),
    })
}
