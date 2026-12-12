//! Built-in subagent role catalog and strict parent-privilege intersection.

use std::borrow::Cow;

use crate::policy::catalog;
use af_core::id::Uuid7;
use af_wire::policy::ExecutionPolicy;
use af_wire::subagent_verb::WorkspaceMode;

use crate::error::{Result, query};

use super::{SubagentRefusal, SubagentSpec, sql};

/// Built-in read-only research role name.
pub const BUILTIN_RESEARCH: &str = "research";
/// Built-in full coding role name.
pub const BUILTIN_CODER: &str = "coder";
/// Built-in read-only + test execution verifier role name.
pub const BUILTIN_VERIFIER: &str = "verifier";

/// Write and mutating tools withheld from read-only subagents (`write_tools = false`).
const WRITE_TOOLS: &[&str] = &[
    "file_write",
    "file_edit",
    "apply_patch",
    "git",
    "run_command",
    "manage_process",
    "memory_store",
    "memory_forget",
    "fleet_steer",
    "schedule",
    "trigger_add",
    "trigger_remove",
    "request_access",
    "message",
    "notify",
];

/// Tools required for verifying/testing without modifying files.
const VERIFIER_EXEC_TOOLS: &[&str] = &["run_command", "manage_process"];

/// Parent lane effective capability ceiling read from its `subagent_spec` (or
/// unrestricted fleet root when `subagent_spec` is `None`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParentCapabilities {
    /// Whether the parent lane holds write capabilities.
    pub write_tools: bool,
    /// Whether the parent lane holds MCP tool capabilities.
    pub mcp_tools: bool,
    /// Whether the parent lane may spawn subagents.
    pub subagent_tools: bool,
}

impl ParentCapabilities {
    /// Extracts effective capabilities from a parent lane's optional `subagent_spec`.
    #[must_use]
    pub fn from_spec(spec: Option<&SubagentSpec>) -> Self {
        spec.map_or(
            Self {
                write_tools: true,
                mcp_tools: true,
                subagent_tools: true,
            },
            |parent| Self {
                write_tools: parent.write_tools,
                mcp_tools: parent.mcp_tools,
                subagent_tools: parent.subagent_tools,
            },
        )
    }

    /// Rejects any requested capability bit exceeding this parent's ceiling.
    ///
    /// # Errors
    /// Returns [`SubagentRefusal::PrivilegeDenied`] (`403 UZ-SUBAGENT-003`) if
    /// any requested capability exceeds the parent's policy.
    pub const fn ensure_allows(
        self,
        write_tools: bool,
        mcp_tools: bool,
        subagent_tools: bool,
    ) -> Result<(), SubagentRefusal> {
        if (write_tools && !self.write_tools)
            || (mcp_tools && !self.mcp_tools)
            || (subagent_tools && !self.subagent_tools)
        {
            return Err(SubagentRefusal::PrivilegeDenied);
        }
        Ok(())
    }
}

/// Whether shell execution tools stay enabled for a resolved subagent role.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExecAccess {
    /// Role may run verification or coding commands (`run_command`, `manage_process`).
    Allowed,
    /// Role stays read-only with no shell command execution.
    Denied,
}

/// Resolved role profile (built-in or custom) before workspace-mode narrowing.
#[derive(Debug, Clone)]
pub struct RoleProfile {
    /// Canonical type name (`research`, `coder`, `verifier`, or custom name).
    pub type_name: String,
    /// System prompt instructions bound to invocations of this role.
    pub system_prompt: String,
    /// Requested write capability.
    pub write_tools: bool,
    /// Requested MCP tool capability.
    pub mcp_tools: bool,
    /// Requested nested subagent capability.
    pub subagent_tools: bool,
    /// Whether `run_command`/`manage_process` stay enabled for verification.
    pub exec_access: ExecAccess,
}

/// Returns true when `name` matches one of the three built-in role names.
#[must_use]
pub fn is_builtin_role(name: &str) -> bool {
    matches!(name, BUILTIN_RESEARCH | BUILTIN_CODER | BUILTIN_VERIFIER)
}

/// Resolves a built-in role profile if `name` is `research`, `coder`, or `verifier`.
#[must_use]
pub fn builtin_role(name: &str) -> Option<RoleProfile> {
    match name {
        BUILTIN_RESEARCH => Some(RoleProfile {
            type_name: BUILTIN_RESEARCH.to_owned(),
            system_prompt: "You are a read-only research subagent. Inspect files, search the codebase, and report grounded findings with exact paths and citations without modifying files.".to_owned(),
            write_tools: false,
            mcp_tools: false,
            subagent_tools: false,
            exec_access: ExecAccess::Denied,
        }),
        BUILTIN_CODER => Some(RoleProfile {
            type_name: BUILTIN_CODER.to_owned(),
            system_prompt: "You are an isolated coding subagent. Implement the assigned changes cleanly in your workspace, verify with focused tests, and report what changed.".to_owned(),
            write_tools: true,
            mcp_tools: true,
            subagent_tools: true,
            exec_access: ExecAccess::Allowed,
        }),
        BUILTIN_VERIFIER => Some(RoleProfile {
            type_name: BUILTIN_VERIFIER.to_owned(),
            system_prompt: "You are a verification subagent. Run tests, inspect outputs, and verify behavior without editing tracked files; report exact pass/fail evidence.".to_owned(),
            write_tools: false,
            mcp_tools: false,
            subagent_tools: false,
            exec_access: ExecAccess::Allowed,
        }),
        _ => None,
    }
}

/// Computes the child's effective allowed tool list by strictly intersecting
/// the parent's tool list with the resolved role profile and workspace mode.
#[must_use]
pub fn intersect_tools(
    parent_tools: Option<&[String]>,
    profile: &RoleProfile,
    workspace: WorkspaceMode,
    child_depth: u8,
) -> Vec<String> {
    let effective_write = profile.write_tools && workspace != WorkspaceMode::Inherit;
    let effective_subagent = profile.subagent_tools && child_depth < super::MAX_SUBAGENT_DEPTH;
    let base: Vec<String> = parent_tools.map_or_else(
        || {
            catalog::PUBLISHED
                .iter()
                .chain(&catalog::SUB_AGENTS)
                .chain(profile.mcp_tools.then_some(&catalog::TOOL_SEARCH))
                .map(|&name| name.to_owned())
                .collect()
        },
        <[String]>::to_vec,
    );
    base.into_iter()
        .filter(|tool| {
            let name = tool.as_str();
            if catalog::TASK_TOOLS.contains(&name) {
                return false;
            }
            if !effective_write && WRITE_TOOLS.contains(&name) {
                let keep_exec = profile.exec_access == ExecAccess::Allowed
                    && workspace != WorkspaceMode::Inherit
                    && VERIFIER_EXEC_TOOLS.contains(&name);
                if !keep_exec {
                    return false;
                }
            }
            effective_subagent
                || !matches!(
                    name,
                    "define_subagent" | "invoke_subagent" | "manage_subagents"
                )
        })
        .collect()
}

/// Narrows an assembled fleet [`ExecutionPolicy`] to the immutable intersected
/// tool list recorded in `spec.allowed_tools`.
pub fn narrow_policy(policy: &mut ExecutionPolicy<'_>, spec: &SubagentSpec) {
    policy.tools.retain(|tool| {
        spec.allowed_tools
            .iter()
            .any(|allowed| allowed.as_str() == tool.as_ref())
    });
    if !spec.mcp_tools {
        policy
            .tools
            .retain(|tool| !tool.starts_with("mcp__") && tool.as_ref() != catalog::TOOL_SEARCH);
        policy.mcp_servers.clear();
    }
    if !spec.write_tools
        && let Some(binding) = &mut policy.repository_binding
    {
        binding.access = af_wire::policy::RepositoryAccess::Read;
    }
    // Always keep `send_message` if present in parent policy so child can message parent/peers.
    if !policy.tools.iter().any(|t| t.as_ref() == "send_message")
        && spec.allowed_tools.iter().any(|t| t == "send_message")
    {
        policy.tools.push(Cow::Borrowed("send_message"));
    }
}

#[derive(Debug, sqlx::FromRow)]
struct CustomRoleRow {
    name: String,
    system_prompt: String,
    write_tools: bool,
    mcp_tools: bool,
    subagent_tools: bool,
}

/// Resolves a built-in (`research`, `coder`, `verifier`) or root-lane custom role.
pub(super) async fn resolve_profile(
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
        .map_err(query("invoke subagent"))?;
    let Some(custom) = found else {
        return Err(SubagentRefusal::UnknownRole.into());
    };
    Ok(RoleProfile {
        type_name: custom.name,
        system_prompt: custom.system_prompt,
        write_tools: custom.write_tools,
        mcp_tools: custom.mcp_tools,
        subagent_tools: custom.subagent_tools,
        exec_access: if custom.write_tools {
            ExecAccess::Allowed
        } else {
            ExecAccess::Denied
        },
    })
}

/// Builds the persisted `SubagentSpec` for a newly spawned child lane.
pub(super) fn build_child_spec(
    child_id: &Uuid7,
    parent_spec: Option<&SubagentSpec>,
    parent_head_checkpoint_id: Option<&Uuid7>,
    root_durable_task_id: Option<Uuid7>,
    profile: &RoleProfile,
    workspace: WorkspaceMode,
    next_depth: u8,
) -> SubagentSpec {
    let parent_caps = ParentCapabilities::from_spec(parent_spec);
    let requested_write = profile.write_tools && workspace != WorkspaceMode::Inherit;
    let parent_checkpoint_id = match workspace {
        WorkspaceMode::Inherit | WorkspaceMode::Share => parent_head_checkpoint_id.cloned(),
        WorkspaceMode::Branch => None,
    };
    let share_branch =
        (workspace == WorkspaceMode::Share).then(|| format!("agentsfleet/subagent/{child_id}"));
    let allowed_tools = intersect_tools(
        parent_spec.map(|spec| spec.allowed_tools.as_slice()),
        profile,
        workspace,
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
            && next_depth < super::MAX_SUBAGENT_DEPTH,
        parent_checkpoint_id,
        share_branch,
        root_durable_task_id,
    }
}
