//! Workspace isolation (`inherit`, `share`, `branch`) and runner-mediated
//! `share` diff overlay handback across same-host and cross-host runners.

use std::borrow::Cow;
use std::time::Duration;

use af_guest_wire::{Ending as GuestEnding, Stream};
use af_wire::subagent_verb::{ShareOverlay, WorkspaceMode};
use afr_engine::Sandbox;
use afr_guest_client::{GuestAgent, Spawn};
use afr_tools::sandbox::checkouts;

use super::{Run, park::Kept};
use crate::report::Ending;

/// Maximum diff patch carried inline on a `share` subagent's terminal report.
// limit: SA04
const SHARE_OVERLAY_MAX_BYTES: usize = 256 * 1024;
/// Timeout for short local `git` branch/diff/apply operations inside the sandbox.
// limit: SA04
const GIT_OP_TIMEOUT: Duration = Duration::from_secs(30);
/// Hardened `git` prefix disabling tenant hooks, fsmonitor, and `file:` transport.
const GIT_SAFE_ARGS: [&str; 6] = [
    "-c",
    "core.hooksPath=/dev/null",
    "-c",
    "core.fsmonitor=false",
    "-c",
    "protocol.file.allow=never",
];

impl Run<'_> {
    /// Applies subagent branch isolation (`share` / `branch`) or merges settled
    /// child `share` overlays onto a waking parent's workspace.
    pub(super) async fn prepare_subagent_workspace(&self, sandbox: &dyn Sandbox) {
        let repos = repo_cwds(&self.payload.policy);
        if let Some(ctx) = self.payload.subagent.as_ref() {
            let branch = match ctx.workspace_mode {
                WorkspaceMode::Inherit => None,
                WorkspaceMode::Share => Some(ctx.share_branch.as_deref().map_or_else(
                    || format!("agentsfleet/subagent/{}", ctx.lane_id),
                    str::to_owned,
                )),
                WorkspaceMode::Branch => Some(format!("agentsfleet/branch/{}", ctx.lane_id)),
            };
            if let Some(branch) = branch {
                for cwd in &repos {
                    checkout_branch(sandbox.agent(), cwd, &branch).await;
                }
            }
            if ctx.workspace_mode == WorkspaceMode::Share {
                let cwd = repos.first().map_or(".", String::as_str);
                let base_oid = resolve_head_oid(sandbox.agent(), cwd).await;
                *self.share_base_oid.lock() = base_oid;
            }
        }
        if !self.payload.share_overlays.is_empty() {
            let cwd = repos.first().map_or(".", String::as_str);
            for overlay in &self.payload.share_overlays {
                apply_overlay(sandbox.agent(), cwd, overlay).await;
            }
        }
    }

    /// Captures a settled `share`-mode subagent's diff patch before its sandbox
    /// tears down so the waking parent can merge it cleanly on any runner host.
    pub(super) async fn capture_share_overlay(
        &self,
        kept: Option<&Kept>,
        ending: &Ending,
    ) -> Option<ShareOverlay<'static>> {
        let ctx = self.payload.subagent.as_ref()?;
        if ctx.workspace_mode != WorkspaceMode::Share || !ending.parkable() {
            return None;
        }
        let sandbox = kept?.sandbox.as_ref();
        let repos = repo_cwds(&self.payload.policy);
        let cwd = repos.first().map_or(".", String::as_str);
        let base_oid = self.share_base_oid.lock().clone();
        let diff = capture_git_diff(sandbox.agent(), cwd, base_oid.as_deref()).await?;
        let branch = ctx.share_branch.as_deref().map_or_else(
            || format!("agentsfleet/subagent/{}", ctx.lane_id),
            str::to_owned,
        );
        Some(ShareOverlay {
            child_lane_id: Cow::Owned(ctx.lane_id.to_string()),
            role: Cow::Owned(ctx.role.to_string()),
            branch: Cow::Owned(branch),
            checkpoint_id: None,
            diff_patch: Some(Cow::Owned(diff)),
        })
    }
}

fn repo_cwds(policy: &af_wire::policy::ExecutionPolicy<'_>) -> Vec<String> {
    let dirs: Vec<String> = checkouts(policy)
        .unwrap_or_default()
        .into_iter()
        .map(|checkout| checkout.name.to_owned())
        .collect();
    if dirs.is_empty() {
        vec![".".to_owned()]
    } else {
        dirs
    }
}

async fn run_git(agent: &dyn GuestAgent, cwd: &str, args: &[&str]) -> Option<(bool, String, bool)> {
    let spawn = Spawn::program("git")
        .args(GIT_SAFE_ARGS.iter().copied().chain(args.iter().copied()))
        .cwd(cwd)
        .timeout(GIT_OP_TIMEOUT);
    let process = agent.spawn(&spawn).await.ok()?;
    let mut stdout = Vec::new();
    let mut truncated = false;
    let ended = process
        .ended(|stream, bytes| {
            if stream == Stream::Stdout && !truncated {
                let remaining = SHARE_OVERLAY_MAX_BYTES.saturating_sub(stdout.len());
                if bytes.len() > remaining {
                    truncated = true;
                } else {
                    stdout.extend_from_slice(&bytes);
                }
            }
        })
        .await?;
    let ok = matches!(ended, GuestEnding::Exited(0));
    Some((ok, String::from_utf8_lossy(&stdout).into_owned(), truncated))
}

async fn checkout_branch(agent: &dyn GuestAgent, cwd: &str, branch: &str) {
    if let Some((false, _, _)) = run_git(agent, cwd, &["checkout", "-B", branch, "--"]).await {
        tracing::warn!(event = "subagent_branch_checkout_failed", cwd, branch);
    }
}

fn is_hex_oid(oid: &str) -> bool {
    matches!(oid.len(), 40 | 64) && oid.bytes().all(|b| b.is_ascii_hexdigit())
}

async fn resolve_head_oid(agent: &dyn GuestAgent, cwd: &str) -> Option<String> {
    let (ok, stdout, truncated) = run_git(agent, cwd, &["rev-parse", "--verify", "HEAD"]).await?;
    let trimmed = stdout.trim();
    (ok && !truncated && is_hex_oid(trimmed)).then(|| trimmed.to_owned())
}

async fn capture_git_diff(
    agent: &dyn GuestAgent,
    cwd: &str,
    base_oid: Option<&str>,
) -> Option<String> {
    let (added, _, _) = run_git(agent, cwd, &["add", "-A"]).await?;
    if !added {
        tracing::warn!(event = "subagent_overlay_stage_add_failed", cwd);
        return None;
    }
    let diff_args: Vec<&str> = base_oid.filter(|oid| is_hex_oid(oid)).map_or_else(
        || vec!["diff", "--cached", "--binary"],
        |base| vec!["diff", "--cached", "--binary", base, "--"],
    );
    let (ok, patch, truncated) = run_git(agent, cwd, &diff_args).await?;
    if truncated {
        tracing::warn!(
            event = "subagent_overlay_diff_too_large",
            cwd,
            limit_bytes = SHARE_OVERLAY_MAX_BYTES
        );
        return None;
    }
    (ok && !patch.trim().is_empty()).then_some(patch)
}

fn is_safe_lane_component(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

async fn apply_overlay(agent: &dyn GuestAgent, cwd: &str, overlay: &ShareOverlay<'_>) {
    let Some(patch) = overlay.diff_patch.as_deref() else {
        return;
    };
    if patch.trim().is_empty() || !is_safe_lane_component(overlay.child_lane_id.as_ref()) {
        return;
    }
    let patch_name = format!(".agentsfleet_overlay_{}.patch", overlay.child_lane_id);
    let patch_path = if cwd == "." {
        patch_name.clone()
    } else {
        format!("{cwd}/{patch_name}")
    };
    if agent
        .write_file(&patch_path, bytes::Bytes::copy_from_slice(patch.as_bytes()))
        .await
        .is_err()
    {
        tracing::warn!(
            event = "subagent_overlay_stage_failed",
            child_lane_id = overlay.child_lane_id.as_ref()
        );
        return;
    }
    let applied = run_git(
        agent,
        cwd,
        &["apply", "--3way", "--whitespace=nowarn", "--", &patch_name],
    )
    .await;
    if matches!(applied, Some((true, _, false))) {
        let _ = run_git(
            agent,
            cwd,
            &["rm", "-f", "--ignore-unmatch", "--", &patch_name],
        )
        .await;
        let _deleted = agent.delete_file(&patch_path).await;
    } else {
        tracing::warn!(
            event = "subagent_overlay_merge_conflict",
            child_lane_id = overlay.child_lane_id.as_ref(),
            branch = overlay.branch.as_ref(),
            patch_path = %patch_path,
            "retained overlay patch file in workspace for manual conflict resolution"
        );
    }
}

#[cfg(test)]
#[path = "subagent_workspace_tests.rs"]
mod tests;
