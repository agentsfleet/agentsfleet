//! Workspace isolation (`inherit`, `share`, `branch`) and runner-mediated
//! `share` diff overlay handback across same-host and cross-host runners.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::time::Duration;

use af_core::error_code;
use af_guest_wire::{Ending as GuestEnding, Stream};
use af_wire::subagent_verb::{ShareOverlay, WorkspaceMode};
use afr_agent::OverlayOutcome;
use afr_engine::Sandbox;
use afr_guest_client::{GuestAgent, Spawn};
use afr_tools::sandbox::checkouts;

use super::subagent_overlay::{
    GIT_SAFE_ARGS, OverlayAssembler, OverlaySection, RepoDiff, SHARE_OVERLAY_MAX_BYTES,
    TRUNCATED_STAT_MAX_BYTES, format_truncated_notice, git_cached_diff_args, is_hex_oid,
    is_safe_lane_component, overlay_file_path, parse_overlay_sections, share_branch_name,
};
use super::{Run, park::Kept};
use crate::report::Ending;

/// Timeout for short local `git` branch/diff/apply operations inside the sandbox.
// limit: SA04
const GIT_OP_TIMEOUT: Duration = Duration::from_secs(30);

impl Run<'_> {
    /// Applies subagent branch isolation (`share` / `branch`) or merges settled
    /// child `share` overlays onto a waking parent's workspace.
    pub(super) async fn prepare_subagent_workspace(&self, sandbox: &dyn Sandbox) {
        let repos = repo_cwds(&self.payload.policy);
        if let Some(ctx) = self.payload.subagent.as_ref() {
            let branch = match ctx.workspace_mode {
                WorkspaceMode::Inherit => None,
                WorkspaceMode::Share => Some(share_branch_name(ctx)),
                WorkspaceMode::Branch => Some(format!("agentsfleet/branch/{}", ctx.lane_id)),
            };
            if let Some(branch) = branch {
                for cwd in &repos {
                    checkout_branch(sandbox.agent(), cwd, &branch).await;
                }
            }
            if ctx.workspace_mode == WorkspaceMode::Share {
                let mut oids = BTreeMap::new();
                for cwd in &repos {
                    if let Some(base_oid) = resolve_head_oid(sandbox.agent(), cwd).await {
                        oids.insert(cwd.clone(), base_oid);
                    }
                }
                *self.share_base_oids.lock() = oids;
            }
        }
        let mut results = Vec::with_capacity(self.payload.share_overlays.len());
        for overlay in &self.payload.share_overlays {
            results.push(apply_overlay(sandbox.agent(), &repos, overlay).await);
        }
        let _set = self.overlay_results.set(results);
    }

    /// Captures a settled `share`-mode subagent's diff patch across all bound
    /// repositories before its sandbox tears down so the waking parent can
    /// merge it cleanly on any runner host.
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
        let base_oids = self.share_base_oids.lock().clone();
        let diff = capture_repos_diff(sandbox.agent(), &repos, &base_oids).await?;
        let branch = share_branch_name(ctx);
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

async fn run_git_limited(
    agent: &dyn GuestAgent,
    cwd: &str,
    args: &[&str],
    max_bytes: usize,
) -> Option<(bool, String, bool)> {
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
                let remaining = max_bytes.saturating_sub(stdout.len());
                if bytes.len() > remaining {
                    truncated = true;
                } else {
                    stdout.extend_from_slice(&bytes);
                }
            }
        })
        .await?;
    let ok = matches!(ended, GuestEnding::Exited(0));
    Some(
        String::from_utf8(stdout)
            .map_or_else(|_| (ok, String::new(), true), |text| (ok, text, truncated)),
    )
}

async fn run_git(agent: &dyn GuestAgent, cwd: &str, args: &[&str]) -> Option<(bool, String, bool)> {
    run_git_limited(agent, cwd, args, SHARE_OVERLAY_MAX_BYTES).await
}

async fn checkout_branch(agent: &dyn GuestAgent, cwd: &str, branch: &str) {
    if let Some((false, _, _)) = run_git(agent, cwd, &["checkout", "-B", branch, "--"]).await {
        tracing::warn!(event = "subagent_branch_checkout_failed", cwd, branch);
    }
}

async fn resolve_head_oid(agent: &dyn GuestAgent, cwd: &str) -> Option<String> {
    let (ok, stdout, truncated) = run_git(agent, cwd, &["rev-parse", "--verify", "HEAD"]).await?;
    let trimmed = stdout.trim();
    (ok && !truncated && is_hex_oid(trimmed)).then(|| trimmed.to_owned())
}

async fn capture_git_stat(agent: &dyn GuestAgent, cwd: &str, base_oid: Option<&str>) -> String {
    let stat_args = git_cached_diff_args("--stat", base_oid);
    match run_git_limited(agent, cwd, &stat_args, TRUNCATED_STAT_MAX_BYTES).await {
        Some((true, stat, _)) => stat,
        _ => String::new(),
    }
}

fn warn_overlay_too_large(cwd: &str) {
    let error_code = error_code::PAYLOAD_TOO_LARGE.as_str();
    tracing::warn!(
        event = "subagent_overlay_diff_too_large",
        error_code,
        cwd,
        limit_bytes = SHARE_OVERLAY_MAX_BYTES
    );
}

async fn capture_repo_diff(
    agent: &dyn GuestAgent,
    cwd: &str,
    base_oid: Option<&str>,
    budget_bytes: usize,
) -> Option<RepoDiff> {
    let (added, _, _) = run_git(agent, cwd, &["add", "-A"]).await?;
    if !added {
        tracing::warn!(event = "subagent_overlay_stage_add_failed", cwd);
        return None;
    }
    if budget_bytes == 0 {
        let stat = capture_git_stat(agent, cwd, base_oid).await;
        if stat.trim().is_empty() {
            return None;
        }
        warn_overlay_too_large(cwd);
        return Some(RepoDiff::Truncated { stat });
    }
    let diff_args = git_cached_diff_args("--binary", base_oid);
    let (ok, patch, truncated) = run_git_limited(agent, cwd, &diff_args, budget_bytes).await?;
    if truncated {
        warn_overlay_too_large(cwd);
        let stat = capture_git_stat(agent, cwd, base_oid).await;
        return Some(RepoDiff::Truncated { stat });
    }
    (ok && !patch.trim().is_empty()).then_some(RepoDiff::Patch(patch))
}

async fn capture_repos_diff(
    agent: &dyn GuestAgent,
    repos: &[String],
    base_oids: &BTreeMap<String, String>,
) -> Option<String> {
    if let [only] = repos {
        let base_oid = base_oids.get(only).map(String::as_str);
        let diff = capture_repo_diff(agent, only, base_oid, SHARE_OVERLAY_MAX_BYTES).await?;
        return Some(match diff {
            RepoDiff::Patch(patch) => patch,
            RepoDiff::Truncated { stat } => {
                format_truncated_notice(only, &stat, SHARE_OVERLAY_MAX_BYTES)
            }
        });
    }
    let mut assembler = OverlayAssembler::new(SHARE_OVERLAY_MAX_BYTES);
    for (idx, cwd) in repos.iter().enumerate() {
        let future = repos.get(idx + 1..).unwrap_or_default();
        let budget = assembler.patch_budget_for(cwd, future);
        let base_oid = base_oids.get(cwd).map(String::as_str);
        if let Some(diff) = capture_repo_diff(agent, cwd, base_oid, budget).await {
            assembler.push(cwd, diff, future);
        }
    }
    assembler.finish()
}

async fn apply_overlay(
    agent: &dyn GuestAgent,
    repos: &[String],
    overlay: &ShareOverlay<'_>,
) -> Vec<OverlayOutcome> {
    let mut results = Vec::new();
    let Some(patch) = overlay.diff_patch.as_deref() else {
        return results;
    };
    if patch.trim().is_empty() || !is_safe_lane_component(overlay.child_lane_id.as_ref()) {
        return results;
    }
    let default_cwd = repos.first().map_or(".", String::as_str);
    for (cwd, section) in parse_overlay_sections(patch, default_cwd) {
        if !repos.iter().any(|allowed| allowed == cwd) {
            let error_code = error_code::INVALID_REQUEST.as_str();
            let child_lane_id = overlay.child_lane_id.as_ref();
            tracing::warn!(
                event = "subagent_overlay_unknown_repo",
                error_code,
                child_lane_id,
                cwd
            );
            results.push(OverlayOutcome::UnknownRepository);
            continue;
        }
        results.push(match section {
            OverlaySection::Patch(body) => apply_repo_patch(agent, cwd, overlay, body).await,
            OverlaySection::Truncated(notice) => {
                record_truncated_overlay(agent, cwd, overlay, notice).await
            }
        });
    }
    results
}

async fn record_truncated_overlay(
    agent: &dyn GuestAgent,
    cwd: &str,
    overlay: &ShareOverlay<'_>,
    notice: &str,
) -> OverlayOutcome {
    let notice_name = format!(
        ".agentsfleet_overlay_{}_truncated.txt",
        overlay.child_lane_id
    );
    let notice_path = overlay_file_path(cwd, &notice_name);
    let written = agent
        .write_file(
            &notice_path,
            bytes::Bytes::copy_from_slice(notice.as_bytes()),
        )
        .await
        .is_ok();
    let error_code = error_code::PAYLOAD_TOO_LARGE.as_str();
    let child_lane_id = overlay.child_lane_id.as_ref();
    let branch = overlay.branch.as_ref();
    tracing::warn!(
        event = "subagent_overlay_truncated_not_applied",
        error_code,
        child_lane_id,
        branch,
        cwd,
        notice_path = %notice_path,
        written,
        "subagent diff could not be applied automatically"
    );
    OverlayOutcome::Truncated {
        repo: cwd.to_owned(),
        path: written.then_some(notice_path),
    }
}

async fn apply_repo_patch(
    agent: &dyn GuestAgent,
    cwd: &str,
    overlay: &ShareOverlay<'_>,
    patch: &str,
) -> OverlayOutcome {
    let patch_name = format!(".agentsfleet_overlay_{}.patch", overlay.child_lane_id);
    let patch_path = overlay_file_path(cwd, &patch_name);
    if agent
        .write_file(&patch_path, bytes::Bytes::copy_from_slice(patch.as_bytes()))
        .await
        .is_err()
    {
        tracing::warn!(
            event = "subagent_overlay_stage_failed",
            child_lane_id = overlay.child_lane_id.as_ref(),
            cwd
        );
        return OverlayOutcome::StageFailed(cwd.to_owned());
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
        OverlayOutcome::Applied(cwd.to_owned())
    } else {
        tracing::warn!(
            event = "subagent_overlay_merge_conflict",
            child_lane_id = overlay.child_lane_id.as_ref(),
            branch = overlay.branch.as_ref(),
            cwd,
            patch_path = %patch_path,
            "retained overlay patch file in workspace for manual conflict resolution"
        );
        OverlayOutcome::ApplyFailed { path: patch_path }
    }
}

#[cfg(test)]
#[path = "subagent_workspace_tests.rs"]
mod tests;
