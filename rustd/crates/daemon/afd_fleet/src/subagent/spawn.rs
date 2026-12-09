//! Spawning cross-turn async subagent lanes on `exec.lanes` with deterministic
//! tree locking, depth/fan-out caps, and strict parent-privilege intersection.

use af_core::id::Uuid7;
use af_observability::metrics::label::subagent::{
    SubagentDepth, SubagentInvokeOutcome, SubagentWorkspaceMode,
};
use af_observability::producers;
use af_wire::subagent_verb::WorkspaceMode;
use af_wire::turn::TurnKind;
use afd_db::Precondition as _;
use jiff::Timestamp;
use sqlx::Connection as _;

use crate::error::{Result, query, stale_fence};
use crate::run::Standing;
use crate::run::store::Runs;
use crate::run::write_fence::WriteFence;

use super::policy::{ParentCapabilities, RoleProfile, builtin_role, intersect_tools};
use super::{
    LaneLineage, MAX_OPEN_SUBAGENTS, MAX_SUBAGENT_DEPTH, SubagentRefusal, SubagentSpec, sql,
};

const CONTEXT_SPAWN: &str = "invoke subagent";

/// Validated input for `invoke_subagent`.
#[derive(Debug, Clone, Copy)]
pub struct InvokeSubagent<'a> {
    /// Built-in (`research`, `coder`, `verifier`) or custom role name.
    pub type_name: &'a str,
    /// Per-invocation instance label.
    pub role: &'a str,
    /// Initial task prompt queued into the child's `exec.inbox`.
    pub prompt: &'a str,
    /// Optional model override (validated against parent policy).
    pub model: Option<&'a str>,
    /// Workspace isolation mode (`inherit`, `share`, or `branch`).
    pub workspace: WorkspaceMode,
}

/// Newly opened cross-turn subagent lane returned immediately to the parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpawnedSubagent {
    /// Minted child `exec.lanes.id` (`conversation_id`).
    pub conversation_id: Uuid7,
    /// Per-invocation role label.
    pub role: String,
    /// Resolved built-in or custom role name.
    pub type_name: String,
    /// Applied workspace isolation mode.
    pub workspace_mode: WorkspaceMode,
    /// Initial lane status (`idle`).
    pub status: String,
}

#[derive(Debug, sqlx::FromRow)]
struct CustomRoleRow {
    name: String,
    system_prompt: String,
    write_tools: bool,
    mcp_tools: bool,
    subagent_tools: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct LockedLaneRow {
    id: Uuid7,
    status: String,
    head_checkpoint_id: Option<Uuid7>,
    subagent_spec: Option<sqlx::types::Json<SubagentSpec>>,
}

#[derive(Debug, sqlx::FromRow)]
struct InsertedChild {
    lane_id: Uuid7,
}

impl Runs {
    /// Opens a child `exec.lanes` row under the caller's lane, queues its initial
    /// prompt in `exec.inbox`, and wakes the scheduler immediately.
    ///
    /// # Errors
    /// Refuses stale fences (`409`), cancelled parent lanes (`409`), depth > 2 or
    /// open > 8 (`400 UZ-SUBAGENT-001`), unknown roles (`400`), capability or
    /// model escalations (`403 UZ-SUBAGENT-003`), and datastore failures.
    pub async fn invoke_subagent(
        &self,
        standing: &Standing,
        request: InvokeSubagent<'_>,
        guard: &WriteFence,
        now: Timestamp,
    ) -> Result<SpawnedSubagent> {
        let mut connection = self.pool().acquire().await?;
        let mut tx = connection.begin().await.map_err(query(CONTEXT_SPAWN))?;
        if !guard.holds(&mut tx).await.map_err(query(CONTEXT_SPAWN))? {
            return Err(stale_fence());
        }
        let lineage: LaneLineage = sqlx::query_as(sql::LOAD_LANE_LINEAGE)
            .bind(&standing.lane_id)
            .fetch_optional(&mut *tx)
            .await
            .map_err(query(CONTEXT_SPAWN))?
            .ok_or(SubagentRefusal::LaneNotFound)?;
        let ws_label = workspace_label(request.workspace);
        let next_depth = lineage.depth_u8().saturating_add(1);
        let depth_label = SubagentDepth::from_depth(next_depth);

        let parent_locked =
            lock_parent_and_check_caps(&mut tx, &lineage, ws_label, depth_label).await?;
        let profile = resolve_profile(&mut tx, &lineage.root_lane_id, request.type_name).await?;
        validate_privileges(
            &mut tx,
            standing,
            request,
            &parent_locked,
            &profile,
            (ws_label, depth_label),
        )
        .await?;
        let (child_id, turn_id) = (self.entropy().uuid7(now)?, self.entropy().uuid7(now)?);
        let spec = build_child_spec(
            &child_id,
            &lineage,
            &parent_locked,
            &profile,
            request,
            next_depth,
        );
        let inserted =
            insert_child_row(&mut tx, standing, (&child_id, &turn_id), request, &spec).await?;
        tx.commit().await.map_err(query(CONTEXT_SPAWN))?;

        producers::fleet::subagent::invoked(ws_label, depth_label, SubagentInvokeOutcome::Spawned);
        afd_bus::wake::publish(&self.streams(), inserted.lane_id.clone()).await;
        let status = af_core::lane::status::IDLE;
        super::tail::publish_spawned(
            self,
            super::tail::SubagentEvent {
                fleet_id: &standing.fleet_id,
                turn_id: &standing.turn_id,
                parent_lane_id: &standing.lane_id,
                child_lane_id: &inserted.lane_id,
                role: request.role,
                workspace_mode: request.workspace.as_str(),
                status,
            },
        )
        .await;

        Ok(SpawnedSubagent {
            conversation_id: inserted.lane_id,
            role: request.role.to_owned(),
            type_name: spec.type_name,
            workspace_mode: request.workspace,
            status: status.to_owned(),
        })
    }
}

async fn lock_parent_and_check_caps(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    lineage: &LaneLineage,
    ws_label: SubagentWorkspaceMode,
    depth_label: SubagentDepth,
) -> Result<LockedLaneRow> {
    let lock_ids = if lineage.root_lane_id == lineage.id {
        vec![lineage.id.clone()]
    } else {
        vec![lineage.root_lane_id.clone(), lineage.id.clone()]
    };
    let locked: Vec<LockedLaneRow> = sqlx::query_as(sql::LOCK_LANES)
        .bind(&lock_ids)
        .fetch_all(&mut **tx)
        .await
        .map_err(query(CONTEXT_SPAWN))?;
    let parent_locked = locked
        .into_iter()
        .find(|row| row.id == lineage.id)
        .ok_or(SubagentRefusal::LaneNotFound)?;
    if parent_locked.status == af_core::lane::status::CANCELLED {
        return Err(SubagentRefusal::LaneCancelled.into());
    }
    if lineage.depth_u8() >= MAX_SUBAGENT_DEPTH {
        producers::fleet::subagent::invoked(
            ws_label,
            depth_label,
            SubagentInvokeOutcome::CapReached,
        );
        return Err(SubagentRefusal::DepthCapReached.into());
    }
    let open_statuses = [af_core::lane::status::IDLE, af_core::lane::status::RUNNING];
    let open_count: i64 = sqlx::query_scalar(sql::COUNT_OPEN_SUBAGENTS)
        .bind(&lineage.root_lane_id)
        .bind(&open_statuses[..])
        .fetch_one(&mut **tx)
        .await
        .map_err(query(CONTEXT_SPAWN))?;
    if usize::try_from(open_count).unwrap_or(usize::MAX) >= MAX_OPEN_SUBAGENTS {
        producers::fleet::subagent::invoked(
            ws_label,
            depth_label,
            SubagentInvokeOutcome::CapReached,
        );
        return Err(SubagentRefusal::OpenCapReached.into());
    }
    Ok(parent_locked)
}

async fn validate_privileges(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    standing: &Standing,
    request: InvokeSubagent<'_>,
    parent_locked: &LockedLaneRow,
    profile: &RoleProfile,
    (ws_label, depth_label): (SubagentWorkspaceMode, SubagentDepth),
) -> Result<()> {
    let parent_spec = parent_locked.subagent_spec.as_ref().map(|json| &json.0);
    let parent_caps = ParentCapabilities::from_spec(parent_spec);
    let requested_write = profile.write_tools && request.workspace != WorkspaceMode::Inherit;
    if let Err(refused) =
        parent_caps.ensure_allows(requested_write, profile.mcp_tools, profile.subagent_tools)
    {
        producers::fleet::subagent::invoked(
            ws_label,
            depth_label,
            SubagentInvokeOutcome::PrivilegeDenied,
        );
        return Err(refused.into());
    }
    if let Some(model_override) = request.model {
        let allowed: bool = sqlx::query_scalar(sql::CHECK_MODEL_ALLOWED)
            .bind(&standing.tenant_id)
            .bind(&standing.model)
            .bind(model_override)
            .bind(&standing.fleet_id)
            .fetch_one(&mut **tx)
            .await
            .map_err(query(CONTEXT_SPAWN))?;
        if !allowed {
            producers::fleet::subagent::invoked(
                ws_label,
                depth_label,
                SubagentInvokeOutcome::PrivilegeDenied,
            );
            return Err(SubagentRefusal::ModelDenied.into());
        }
    }
    Ok(())
}

fn build_child_spec(
    child_id: &Uuid7,
    lineage: &LaneLineage,
    parent_locked: &LockedLaneRow,
    profile: &RoleProfile,
    request: InvokeSubagent<'_>,
    next_depth: u8,
) -> SubagentSpec {
    let parent_spec = parent_locked.subagent_spec.as_ref().map(|json| &json.0);
    let parent_caps = ParentCapabilities::from_spec(parent_spec);
    let requested_write = profile.write_tools && request.workspace != WorkspaceMode::Inherit;
    let parent_checkpoint_id = match request.workspace {
        WorkspaceMode::Inherit | WorkspaceMode::Share => parent_locked.head_checkpoint_id.clone(),
        WorkspaceMode::Branch => None,
    };
    let share_branch = (request.workspace == WorkspaceMode::Share)
        .then(|| format!("agentsfleet/subagent/{child_id}"));
    let allowed_tools = intersect_tools(
        parent_spec.map(|spec| spec.allowed_tools.as_slice()),
        profile,
        request.workspace,
        next_depth,
    );
    SubagentSpec {
        type_name: profile.type_name.clone(),
        system_prompt: profile.system_prompt.clone(),
        allowed_tools,
        write_tools: requested_write && parent_caps.write_tools,
        mcp_tools: profile.mcp_tools && parent_caps.mcp_tools,
        subagent_tools: profile.subagent_tools
            && parent_caps.subagent_tools
            && next_depth < MAX_SUBAGENT_DEPTH,
        parent_checkpoint_id,
        share_branch,
        root_durable_task_id: lineage.root_durable_task_id(),
    }
}

async fn insert_child_row(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    standing: &Standing,
    (child_id, turn_id): (&Uuid7, &Uuid7),
    request: InvokeSubagent<'_>,
    spec: &SubagentSpec,
) -> Result<InsertedChild> {
    let actor = format!("subagent:{}", standing.lane_id);
    let initial_body = serde_json::json!({
        "message": request.prompt,
        "sender_lane_id": standing.lane_id.as_str(),
        "role": request.role,
        "type_name": spec.type_name,
        "workspace_mode": request.workspace.as_str(),
    });
    sqlx::query_as(sql::INSERT_CHILD_LANE)
        .bind(child_id)
        .bind(&standing.workspace_id)
        .bind(&standing.fleet_id)
        .bind(&standing.tenant_id)
        .bind(&standing.lane_id)
        .bind(af_core::lane::lane_type::SUBAGENT)
        .bind(request.role)
        .bind(request.model)
        .bind(request.workspace.as_str())
        .bind(af_core::lane::status::IDLE)
        .bind(spec.parent_checkpoint_id.as_ref())
        .bind(sqlx::types::Json(spec))
        .bind(turn_id)
        .bind(TurnKind::SubagentMsg.as_str())
        .bind(&actor)
        .bind(af_core::turn::status::RECEIVED)
        .bind(sqlx::types::Json(&initial_body))
        .fetch_one(&mut **tx)
        .await
        .map_err(query(CONTEXT_SPAWN))
}

async fn resolve_profile(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    root_lane_id: &Uuid7,
    type_name: &str,
) -> Result<RoleProfile> {
    if let Some(profile) = builtin_role(type_name) {
        return Ok(profile);
    }
    let found: Option<CustomRoleRow> = sqlx::query_as(sql::FIND_ROLE)
        .bind(root_lane_id)
        .bind(type_name)
        .fetch_optional(&mut **tx)
        .await
        .map_err(query(CONTEXT_SPAWN))?;
    let Some(custom) = found else {
        return Err(SubagentRefusal::UnknownRole.into());
    };
    Ok(RoleProfile {
        type_name: custom.name,
        system_prompt: custom.system_prompt,
        write_tools: custom.write_tools,
        mcp_tools: custom.mcp_tools,
        subagent_tools: custom.subagent_tools,
        allow_exec: custom.write_tools,
    })
}

const fn workspace_label(mode: WorkspaceMode) -> SubagentWorkspaceMode {
    match mode {
        WorkspaceMode::Inherit => SubagentWorkspaceMode::Inherit,
        WorkspaceMode::Share => SubagentWorkspaceMode::Share,
        WorkspaceMode::Branch => SubagentWorkspaceMode::Branch,
    }
}
