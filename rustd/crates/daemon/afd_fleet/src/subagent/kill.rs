//! Listing and recursive CTE termination (`kill`, `kill_all`) for cross-turn
//! async subagents.

use std::collections::BTreeSet;

use af_core::id::Uuid7;
use af_wire::subagent_verb::WorkspaceMode;
use afd_db::Precondition as _;
use jiff::Timestamp;
use sqlx::Connection as _;

use crate::error::{Result, query, stale_fence};
use crate::run::Standing;
use crate::run::sql as run_sql;
use crate::run::store::Runs;
use crate::run::write_fence::WriteFence;

use super::{CancelTarget, LaneLineage, MAX_LIST_SUBAGENTS, RawSubagentRow, SubagentRefusal, sql};

const CONTEXT_LIST: &str = "list subagents";
const CONTEXT_KILL: &str = "kill subagents";

/// One subagent lane view returned by runner and tenant list operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentRow {
    /// Subagent lane `UUIDv7` (`conversation_id`).
    pub conversation_id: Uuid7,
    /// Direct parent lane `UUIDv7`.
    pub parent_lane_id: Uuid7,
    /// Per-invocation role label.
    pub role: String,
    /// Built-in or custom role definition name.
    pub type_name: String,
    /// Workspace isolation mode.
    pub workspace_mode: WorkspaceMode,
    /// Current lane status (`idle`, `running`, `completed`, `failed`, `cancelled`).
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

    /// Lists subagent lanes belonging to a fleet in a workspace (newest first).
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn list_fleet_subagents(
        &self,
        workspace_id: &Uuid7,
        fleet_id: &Uuid7,
    ) -> Result<Vec<SubagentRow>> {
        let mut connection = self.database.acquire().await?;
        let rows: Vec<RawSubagentRow> = sqlx::query_as(sql::LIST_FLEET_SUBAGENTS)
            .bind(fleet_id)
            .bind(workspace_id)
            .bind(af_core::lane::lane_type::SUBAGENT)
            .bind(MAX_LIST_SUBAGENTS)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_LIST))?;
        Ok(rows.into_iter().map(RawSubagentRow::into_row).collect())
    }
}

/// Result of a recursive `kill` or `kill_all` operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KillOutcome {
    /// Every cancelled subagent lane ID (including recursive descendants).
    pub cancelled_ids: Vec<Uuid7>,
    /// Active runner attempts for which `Down::Cancel` was published.
    pub cancel_targets: Vec<CancelTarget>,
}

#[derive(Debug, sqlx::FromRow)]
struct KilledRow {
    thread_id: Uuid7,
    parent_thread_id: Option<Uuid7>,
    role_name: Option<String>,
    workspace_mode: Option<String>,
    run_id: Option<Uuid7>,
    runner_id: Option<Uuid7>,
    orphaned_checkpoint_id: Option<Uuid7>,
}

impl Runs {
    /// Lists all subagents in the caller's conversation tree (oldest first).
    ///
    /// # Errors
    /// Reports a missing lane or datastore failure.
    pub async fn list_tree_subagents(&self, standing: &Standing) -> Result<Vec<SubagentRow>> {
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
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_LIST))?;
        Ok(rows.into_iter().map(RawSubagentRow::into_row).collect())
    }

    /// Lists subagent lanes belonging to a fleet in a workspace for the tenant read API.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn list_fleet_subagents(
        &self,
        workspace_id: &Uuid7,
        fleet_id: &Uuid7,
    ) -> Result<Vec<SubagentRow>> {
        let mut connection = self.pool().acquire().await?;
        let rows: Vec<RawSubagentRow> = sqlx::query_as(sql::LIST_FLEET_SUBAGENTS)
            .bind(fleet_id)
            .bind(workspace_id)
            .bind(af_core::lane::lane_type::SUBAGENT)
            .bind(MAX_LIST_SUBAGENTS)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_LIST))?;
        Ok(rows.into_iter().map(RawSubagentRow::into_row).collect())
    }

    /// Recursively cancels the named subagent IDs and all their descendants
    /// under the root lane lock so concurrent depth-2 spawns cannot escape.
    ///
    /// # Errors
    /// Refuses stale fences (`409`), unknown targets (`404`), and datastore errors.
    pub async fn kill_subagents(
        &self,
        standing: &Standing,
        target_ids: &[Uuid7],
        guard: &WriteFence,
    ) -> Result<KillOutcome> {
        let mut connection = self.pool().acquire().await?;
        let mut tx = connection.begin().await.map_err(query(CONTEXT_KILL))?;
        lock_tree_and_check_fence(&mut tx, standing, guard).await?;
        let killed: Vec<KilledRow> = sqlx::query_as(sql::KILL_SUBTREE)
            .bind(target_ids)
            .bind(&standing.lane_id)
            .bind(&standing.fleet_id)
            .bind(&standing.workspace_id)
            .bind(af_core::lane::status::CANCELLED)
            .bind(run_sql::RUN_STATUS_ACTIVE)
            .bind(af_core::turn::status::CANCELLED)
            .bind(af_core::lane::lane_type::SUBAGENT)
            .fetch_all(&mut *tx)
            .await
            .map_err(query(CONTEXT_KILL))?;
        if killed.is_empty() {
            return Err(SubagentRefusal::LaneNotFound.into());
        }
        finalize_kill(self, standing, tx, killed).await
    }

    /// Recursively cancels every descendant subagent lane beneath the caller.
    ///
    /// # Errors
    /// Refuses stale fences (`409`) and datastore errors.
    pub async fn kill_all_subagents(
        &self,
        standing: &Standing,
        guard: &WriteFence,
    ) -> Result<KillOutcome> {
        let mut connection = self.pool().acquire().await?;
        let mut tx = connection.begin().await.map_err(query(CONTEXT_KILL))?;
        lock_tree_and_check_fence(&mut tx, standing, guard).await?;
        let killed: Vec<KilledRow> = sqlx::query_as(sql::KILL_ALL_DESCENDANTS)
            .bind(&standing.lane_id)
            .bind(&standing.fleet_id)
            .bind(&standing.workspace_id)
            .bind(af_core::lane::status::CANCELLED)
            .bind(run_sql::RUN_STATUS_ACTIVE)
            .bind(af_core::turn::status::CANCELLED)
            .bind(af_core::lane::lane_type::SUBAGENT)
            .fetch_all(&mut *tx)
            .await
            .map_err(query(CONTEXT_KILL))?;
        finalize_kill(self, standing, tx, killed).await
    }
}

/// Locks the caller's root thread and all its current descendants in ascending
/// `id` order BEFORE checking `WriteFence` (`loops.runs FOR SHARE`), preserving
/// the global `loops.threads -> loops.runs` lock DAG.
async fn lock_tree_and_check_fence(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    standing: &Standing,
    guard: &WriteFence,
) -> Result<()> {
    let Some(lineage): Option<LaneLineage> = sqlx::query_as(sql::LOAD_LANE_LINEAGE)
        .bind(&standing.lane_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(query(CONTEXT_KILL))?
    else {
        if !guard.holds(tx).await.map_err(query(CONTEXT_KILL))? {
            return Err(stale_fence());
        }
        return Err(SubagentRefusal::LaneNotFound.into());
    };
    let _root: Vec<Uuid7> = sqlx::query_scalar(sql::LOCK_ROOT_LANE)
        .bind(&lineage.root_thread_id)
        .bind(&standing.fleet_id)
        .bind(&standing.workspace_id)
        .fetch_all(&mut **tx)
        .await
        .map_err(query(CONTEXT_KILL))?;
    let _descendants: Vec<Uuid7> = sqlx::query_scalar(sql::LOCK_TREE_DESCENDANTS)
        .bind(&lineage.root_thread_id)
        .bind(&standing.fleet_id)
        .bind(&standing.workspace_id)
        .bind(af_core::lane::lane_type::SUBAGENT)
        .fetch_all(&mut **tx)
        .await
        .map_err(query(CONTEXT_KILL))?;
    if !guard.holds(tx).await.map_err(query(CONTEXT_KILL))? {
        return Err(stale_fence());
    }
    Ok(())
}

async fn finalize_kill(
    runs: &Runs,
    standing: &Standing,
    mut tx: sqlx::Transaction<'_, sqlx::Postgres>,
    killed: Vec<KilledRow>,
) -> Result<KillOutcome> {
    let (lane_set, cancel_targets, orphaned_checkpoints, settled_tails) =
        collect_killed_rows(standing, killed);
    if !orphaned_checkpoints.is_empty() {
        sqlx::query(sql::GC_SUBAGENT_CHECKPOINTS)
            .bind(&orphaned_checkpoints)
            .bind(&standing.workspace_id)
            .execute(&mut *tx)
            .await
            .map_err(query(CONTEXT_KILL))?;
    }
    tx.commit().await.map_err(query(CONTEXT_KILL))?;
    notify_after_kill(
        runs,
        !orphaned_checkpoints.is_empty(),
        &cancel_targets,
        &settled_tails,
    )
    .await;
    Ok(KillOutcome {
        cancelled_ids: lane_set.into_iter().collect(),
        cancel_targets,
    })
}

fn collect_killed_rows(
    standing: &Standing,
    killed: Vec<KilledRow>,
) -> (
    BTreeSet<Uuid7>,
    Vec<CancelTarget>,
    Vec<Uuid7>,
    Vec<super::SettleTail>,
) {
    let mut lane_set = BTreeSet::new();
    let mut cancel_targets = Vec::new();
    let mut orphaned_checkpoints = Vec::new();
    let mut settled_tails = Vec::new();
    for row in killed {
        if lane_set.insert(row.thread_id.clone()) {
            settled_tails.push(super::SettleTail {
                fleet_id: standing.fleet_id.clone(),
                turn_id: standing.turn_id.clone(),
                parent_lane_id: row
                    .parent_thread_id
                    .unwrap_or_else(|| standing.lane_id.clone()),
                child_lane_id: row.thread_id,
                role: row.role_name.unwrap_or_else(|| "subagent".to_owned()),
                workspace_mode: row.workspace_mode.unwrap_or_else(|| "inherit".to_owned()),
                status: af_core::lane::status::CANCELLED.to_owned(),
            });
        }
        if let (Some(run_id), Some(runner_id)) = (row.run_id, row.runner_id) {
            cancel_targets.push(CancelTarget { runner_id, run_id });
        }
        if let Some(ckpt_id) = row.orphaned_checkpoint_id {
            orphaned_checkpoints.push(ckpt_id);
        }
    }
    (
        lane_set,
        cancel_targets,
        orphaned_checkpoints,
        settled_tails,
    )
}

async fn notify_after_kill(
    runs: &Runs,
    wake_checkpoints: bool,
    cancel_targets: &[CancelTarget],
    settled_tails: &[super::SettleTail],
) {
    if wake_checkpoints {
        crate::durable_task::checkpoint::wake_maintenance(&runs.streams()).await;
    }
    publish_cancels(runs, cancel_targets).await;
    for tail in settled_tails {
        super::tail::publish_settled(runs, tail).await;
    }
}

/// Best-effort post-commit `Down::Cancel` publication to every affected runner host.
pub(crate) async fn publish_cancels(runs: &Runs, targets: &[CancelTarget]) {
    let bus = runs.streams();
    for target in targets {
        let cmd = afd_bus::Command::Cancel {
            run_id: target.run_id.clone(),
        };
        if let Err(err) = cmd.publish(&bus, &target.runner_id).await {
            let (event, runner_id, run_id, reason) = (
                &"subagent_cancel_publish_failed",
                target.runner_id.as_str(),
                target.run_id.as_str(),
                err.to_string(),
            );
            tracing::warn!(event, runner_id, run_id, reason);
        }
    }
}
