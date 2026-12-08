//! What a pull request's head shows: whether it is still open at the bound
//! head, and every check run any app posted there. It decides no completion;
//! a waiting task wakes on it.

use super::{
    BoundPr,
    http::{Session, path},
};
use crate::{Result, durable_task::DurableTaskRefusal};
use serde::{Deserialize, Serialize};

pub(in crate::durable_task) use af_wire::durable_task::DurableTaskCheck as Check;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(in crate::durable_task) struct Snapshot {
    pub open: bool,
    pub head: String,
    pub checks: Vec<Check>,
}

/// Conclusions that indicate a check failed and should wake a waiting task immediately.
pub(in crate::durable_task) fn is_failing_conclusion(conclusion: Option<&str>) -> bool {
    matches!(
        conclusion,
        Some("failure" | "timed_out" | "cancelled" | "action_required" | "startup_failure")
    )
}

impl Snapshot {
    /// Whether the bound head shows check runs and every one has finished,
    /// whatever its conclusion: the moment a waiting task wakes.
    pub(in crate::durable_task) fn checks_finished(&self, target: &BoundPr) -> bool {
        self.open
            && self.head == target.head
            && !self.checks.is_empty()
            && self.checks.iter().all(|check| check.status == "completed")
    }

    /// Whether the bound head's wait has settled: either at least one completed check
    /// failed (immediate wake) or every tracked check on the head has completed (`M266_001` §4).
    pub(in crate::durable_task) fn wait_settled(&self, target: &BoundPr) -> bool {
        if !self.open || self.head != target.head || self.checks.is_empty() {
            return false;
        }
        let any_failed = self
            .checks
            .iter()
            .any(|c| c.status == "completed" && is_failing_conclusion(c.conclusion.as_deref()));
        let all_completed = self.checks.iter().all(|c| c.status == "completed");
        any_failed || all_completed
    }

    /// Whether a check on the bound head finished after `saved` was read: one
    /// `saved` lacked or showed unfinished. Its delivery came while no wait was
    /// armed, and a delivery wakes on any finished check, so this read does too.
    #[cfg(test)]
    pub(in crate::durable_task) fn finished_since(&self, saved: &Self, target: &BoundPr) -> bool {
        self.open
            && self.head == target.head
            && self.checks.iter().any(|check| {
                check.status == "completed"
                    && !saved
                        .checks
                        .iter()
                        .any(|before| before.id == check.id && before.status == "completed")
            })
    }
}

#[derive(Deserialize)]
struct Repository {
    id: u64,
    full_name: String,
}
#[derive(Deserialize)]
struct Endpoint {
    sha: String,
    #[serde(rename = "ref")]
    branch: String,
    repo: Repository,
}
#[derive(Deserialize)]
struct PullRequest {
    number: u32,
    state: String,
    merged: bool,
    head: Endpoint,
    base: Endpoint,
}
#[derive(Deserialize)]
struct CheckRuns {
    total_count: u64,
    check_runs: Vec<CheckRun>,
}
#[derive(Deserialize)]
struct App {
    slug: String,
}
#[derive(Deserialize)]
struct CheckRun {
    id: u64,
    name: String,
    head_sha: String,
    status: String,
    conclusion: Option<String>,
    app: Option<App>,
}

impl Session<'_> {
    /// Two bounded read-only requests: the pull request, then the latest check
    /// run per check on its head, from every app.
    pub(in crate::durable_task) async fn status(&self, target: &BoundPr) -> Result<Snapshot> {
        if self.installation_id != target.installation_id {
            return Err(DurableTaskRefusal::InvalidTarget.into());
        }
        self.read_credential()?;
        let (owner, name) = target
            .repository
            .split_once('/')
            .ok_or(DurableTaskRefusal::InvalidTarget)?;
        let pr: PullRequest = self
            .get(&path(&[
                "repos",
                owner,
                name,
                "pulls",
                &target.number.to_string(),
            ])?)
            .await?;
        if pr.number != target.number
            || pr.base.repo.id != target.repository_id
            || pr.head.repo.id != target.repository_id
            || !pr
                .base
                .repo
                .full_name
                .eq_ignore_ascii_case(&target.repository)
            || pr.head.branch != target.branch
            || pr.base.branch != target.base
        {
            return Err(DurableTaskRefusal::InvalidTarget.into());
        }
        let open = pr.state == "open" && !pr.merged;
        if !open || pr.head.sha != target.head {
            return Ok(Snapshot {
                open,
                head: pr.head.sha,
                checks: Vec::new(),
            });
        }
        // GitHub's page ceiling is 100; a head with more is refused rather
        // than read in part.
        let runs: CheckRuns = self
            .get(&format!(
                "{}?filter=latest&per_page=100",
                path(&["repos", owner, name, "commits", &target.head, "check-runs"])?
            ))
            .await?;
        if runs.total_count > 100
            || u64::try_from(runs.check_runs.len()).unwrap_or(u64::MAX) != runs.total_count
        {
            return Err(DurableTaskRefusal::InvalidTarget.into());
        }
        let mut checks = Vec::with_capacity(runs.check_runs.len());
        for run in runs.check_runs {
            if run.head_sha != target.head || run.id == 0 {
                return Err(DurableTaskRefusal::InvalidTarget.into());
            }
            checks.push(Check {
                id: run.id,
                name: run.name,
                app: run.app.map_or_else(String::new, |app| app.slug),
                status: run.status,
                conclusion: run.conclusion,
            });
        }
        Ok(Snapshot {
            open,
            head: pr.head.sha,
            checks,
        })
    }
}

#[cfg(test)]
#[path = "status_tests.rs"]
mod tests;
