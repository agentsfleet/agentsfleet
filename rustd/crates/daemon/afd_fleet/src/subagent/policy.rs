//! What a child lane receives from its parent: the parent's tools, and
//! read-only repository access for an `inherit` child.

use crate::policy::catalog;
use af_core::id::Uuid7;
use af_wire::policy::ExecutionPolicy;
use af_wire::subagent_verb::WorkspaceMode;

use crate::error::{Result, query};

use super::{SubagentRefusal, SubagentSpec, sql};

/// The tools that start or manage another subagent, withheld at the depth limit.
const NESTING_TOOLS: [&str; 3] = ["define_subagent", "invoke_subagent", "manage_subagents"];

/// The child's tools: its parent's, less the durable-task tools and those withheld at the depth limit.
///
/// A root lane's tools are the whole catalogue, which [`narrow_policy`] then
/// cuts to the fleet's.
#[must_use]
pub fn child_tools(parent_tools: Option<&[String]>, child_depth: u8) -> Vec<String> {
    let nests = child_depth < super::MAX_SUBAGENT_DEPTH;
    let base: Vec<String> = parent_tools.map_or_else(
        || {
            catalog::PUBLISHED
                .iter()
                .chain(std::iter::once(&catalog::NOTIFY))
                .chain(&catalog::SUB_AGENTS)
                .chain(std::iter::once(&catalog::TOOL_SEARCH))
                .map(|&name| name.to_owned())
                .collect()
        },
        <[String]>::to_vec,
    );
    base.into_iter()
        .filter(|tool| {
            let name = tool.as_str();
            !catalog::TASK_TOOLS.contains(&name) && (nests || !NESTING_TOOLS.contains(&name))
        })
        .collect()
}

/// Narrows an assembled fleet [`ExecutionPolicy`] to the tools in `spec.allowed_tools`.
///
/// A read-only child reads the connected repository and cannot push to it.
pub fn narrow_policy(policy: &mut ExecutionPolicy<'_>, spec: &SubagentSpec) {
    policy.tools.retain(|tool| {
        spec.allowed_tools
            .iter()
            .any(|allowed| allowed.as_str() == tool.as_ref())
    });
    if spec.read_only
        && let Some(binding) = &mut policy.repository_binding
    {
        binding.access = af_wire::policy::RepositoryAccess::Read;
        binding.repair_branch = None;
    }
}

/// The prompt of the saved role `type_name` on this root lane.
pub(super) async fn saved_prompt(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    root_lane_id: &Uuid7,
    type_name: &str,
) -> Result<String> {
    let found: Option<String> = sqlx::query_scalar(sql::FIND_ROLE)
        .bind(root_lane_id)
        .bind(type_name)
        .fetch_optional(&mut **tx)
        .await
        .map_err(query("invoke subagent"))?;
    found.ok_or_else(|| SubagentRefusal::UnknownRole.into())
}

/// Builds the persisted `SubagentSpec` for a newly spawned child lane.
pub(super) fn build_child_spec(
    child_id: &Uuid7,
    parent_spec: Option<&SubagentSpec>,
    parent_head_checkpoint_id: Option<&Uuid7>,
    root_durable_task_id: Option<Uuid7>,
    system_prompt: Option<String>,
    workspace: WorkspaceMode,
    next_depth: u8,
) -> SubagentSpec {
    let parent_checkpoint_id = match workspace {
        WorkspaceMode::Inherit | WorkspaceMode::Share => parent_head_checkpoint_id.cloned(),
        WorkspaceMode::Branch => None,
    };
    let share_branch =
        (workspace == WorkspaceMode::Share).then(|| format!("agentsfleet/subagent/{child_id}"));
    SubagentSpec {
        system_prompt,
        allowed_tools: child_tools(
            parent_spec.map(|spec| spec.allowed_tools.as_slice()),
            next_depth,
        ),
        read_only: workspace == WorkspaceMode::Inherit
            || parent_spec.is_some_and(|parent| parent.read_only),
        parent_checkpoint_id,
        share_branch,
        root_durable_task_id,
    }
}
