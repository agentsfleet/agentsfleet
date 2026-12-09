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
const SHARE_OVERLAY_MAX_BYTES: usize = 256 * 1024;
/// Timeout for short local `git` branch/diff/apply operations inside the sandbox.
const GIT_OP_TIMEOUT: Duration = Duration::from_secs(30);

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
        let diff = capture_git_diff(sandbox.agent(), cwd).await?;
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

async fn run_git(agent: &dyn GuestAgent, cwd: &str, args: &[&str]) -> Option<(bool, String)> {
    let spawn = Spawn::program("git")
        .args(args.iter().copied())
        .cwd(cwd)
        .timeout(GIT_OP_TIMEOUT);
    let process = agent.spawn(&spawn).await.ok()?;
    let mut stdout = Vec::new();
    let ended = process
        .ended(|stream, bytes| {
            if stream == Stream::Stdout && stdout.len() < SHARE_OVERLAY_MAX_BYTES {
                let remaining = SHARE_OVERLAY_MAX_BYTES.saturating_sub(stdout.len());
                let take = remaining.min(bytes.len());
                if let Some(slice) = bytes.get(..take) {
                    stdout.extend_from_slice(slice);
                }
            }
        })
        .await?;
    let ok = matches!(ended, GuestEnding::Exited(0));
    Some((ok, String::from_utf8_lossy(&stdout).into_owned()))
}

async fn checkout_branch(agent: &dyn GuestAgent, cwd: &str, branch: &str) {
    if let Some((false, _)) = run_git(agent, cwd, &["checkout", "-B", branch]).await {
        tracing::warn!(event = "subagent_branch_checkout_failed", cwd, branch);
    }
}

async fn capture_git_diff(agent: &dyn GuestAgent, cwd: &str) -> Option<String> {
    let _ = run_git(agent, cwd, &["add", "-A"]).await?;
    let (ok, patch) = run_git(agent, cwd, &["diff", "--cached", "--binary"]).await?;
    (ok && !patch.trim().is_empty()).then_some(patch)
}

async fn apply_overlay(agent: &dyn GuestAgent, cwd: &str, overlay: &ShareOverlay<'_>) {
    let Some(patch) = overlay.diff_patch.as_deref() else {
        return;
    };
    if patch.trim().is_empty() {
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
        &["apply", "--3way", "--whitespace=nowarn", &patch_name],
    )
    .await;
    if matches!(applied, Some((true, _))) {
        let _ = run_git(agent, cwd, &["rm", "-f", "--ignore-unmatch", &patch_name]).await;
        let remove = Spawn::program("rm")
            .args(["-f", &patch_name])
            .cwd(cwd)
            .timeout(GIT_OP_TIMEOUT);
        if let Ok(proc_handle) = agent.spawn(&remove).await {
            let _ended = proc_handle.ended(|_, _| ()).await;
        }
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
