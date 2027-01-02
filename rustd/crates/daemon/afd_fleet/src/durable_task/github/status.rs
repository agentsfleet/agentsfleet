//! What a pull request's head shows: whether it is still open at the bound
//! head, and checks and commit statuses reported there.

use super::{
    BoundPr,
    http::{Session, path},
};
use crate::{Result, durable_task::DurableTaskRefusal};
use af_wire::durable_task::DurableTaskDependency;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// The most check runs GitHub answers with at once.
const PAGE: usize = 100;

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

    /// Canonical sorted settlement signature for `checks`:
    /// - When any completed check failed: sorted `(id, name, conclusion)` of failing checks only,
    ///   preventing wake storms when sibling checks finish after an early failure.
    /// - When all checks completed without failure: sorted `(id, name, conclusion)` of every check.
    /// - Otherwise (`checks` empty or still running with no failures): `None`.
    pub(in crate::durable_task) fn settlement_signature(
        checks: &[Check],
    ) -> Option<Vec<(u64, &str, Option<&str>)>> {
        if checks.is_empty() {
            return None;
        }
        let mut failed: Vec<_> = checks
            .iter()
            .filter(|c| c.status == "completed" && is_failing_conclusion(c.conclusion.as_deref()))
            .map(|c| (c.id, c.name.as_str(), c.conclusion.as_deref()))
            .collect();
        if !failed.is_empty() {
            failed.sort_unstable();
            return Some(failed);
        }
        if checks.iter().all(|c| c.status == "completed") {
            let mut completed: Vec<_> = checks
                .iter()
                .map(|c| (c.id, c.name.as_str(), c.conclusion.as_deref()))
                .collect();
            completed.sort_unstable();
            return Some(completed);
        }
        None
    }

    /// Whether `self` presents the exact same settled check outcome on `target.head`
    /// that `previous` already observed, meaning no new check edge occurred.
    pub(in crate::durable_task) fn same_settlement(
        &self,
        target: &BoundPr,
        previous: Option<&DurableTaskDependency>,
    ) -> bool {
        if !self.wait_settled(target) {
            return false;
        }
        let Some(prev) = previous.filter(|dep| dep.head == target.head) else {
            return false;
        };
        let current = Self::settlement_signature(&self.checks);
        current.is_some() && current == Self::settlement_signature(&prev.checks)
    }
}

#[derive(Deserialize)]
struct Repository {
    id: u64,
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
#[path = "status_contexts.rs"]
mod contexts;

impl Session<'_> {
    /// The pull request, then the latest check run per check on its head, from
    /// every app.
    pub(in crate::durable_task) async fn status(&self, target: &BoundPr) -> Result<Snapshot> {
        self.observe(target, false).await
    }

    pub(in crate::durable_task) async fn completion_status(
        &self,
        target: &BoundPr,
    ) -> Result<Snapshot> {
        self.observe(target, true).await
    }

    async fn observe(&self, target: &BoundPr, complete: bool) -> Result<Snapshot> {
        if self.installation_id != target.installation_id {
            return Err(DurableTaskRefusal::InvalidTarget.into());
        }
        self.read_credential()?;
        let (owner, name) = target
            .repository
            .split_once('/')
            .ok_or(DurableTaskRefusal::InvalidTarget)?;
        let pr = self.pull(target, owner, name).await?;
        let open = pr.state == "open" && !pr.merged;
        if !open || pr.head.sha != target.head {
            return Ok(Snapshot {
                open,
                head: pr.head.sha,
                checks: Vec::new(),
            });
        }
        let mut checks = self.check_runs(owner, name, &target.head, complete).await?;
        // A refresh replaces the saved observation. Keep both sources even
        // while pending so a check-run webhook cannot lose a legacy blocker.
        checks.extend(
            self.commit_statuses(owner, name, &target.head, complete)
                .await?,
        );
        if complete
            && !checks.is_empty()
            && checks.iter().all(|check| {
                check.status == "completed" && check.conclusion.as_deref() == Some("success")
            })
        {
            let latest = self.pull(target, owner, name).await?;
            if latest.state != "open" || latest.merged || latest.head.sha != target.head {
                return Err(DurableTaskRefusal::StaleState.into());
            }
        }
        Ok(Snapshot {
            open,
            head: pr.head.sha,
            checks,
        })
    }

    async fn pull(&self, target: &BoundPr, owner: &str, name: &str) -> Result<PullRequest> {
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
            || pr.head.branch != target.branch
            || pr.base.branch != target.base
        {
            return Err(DurableTaskRefusal::InvalidTarget.into());
        }
        Ok(pr)
    }

    /// The latest run of every check on `head`, from every app, read page by
    /// page. A run posted while they are read moves the others along, so one can
    /// arrive twice; a listing that ends short of its own total changed too, and
    /// is not read as the whole.
    async fn check_runs(
        &self,
        owner: &str,
        name: &str,
        head: &str,
        complete: bool,
    ) -> Result<Vec<Check>> {
        let path = path(&["repos", owner, name, "commits", head, "check-runs"])?;
        let (mut checks, mut seen) = (Vec::new(), BTreeSet::new());
        let mut page = 1_u32;
        let mut expected = None;
        loop {
            let runs: CheckRuns = self
                .get(&format!("{path}?filter=latest&per_page={PAGE}&page={page}"))
                .await?;
            if complete
                && expected
                    .replace(runs.total_count)
                    .is_some_and(|total| total != runs.total_count)
            {
                return Err(DurableTaskRefusal::StaleState.into());
            }
            let full = runs.check_runs.len() == PAGE;
            for run in runs.check_runs {
                if run.head_sha != head || run.id == 0 {
                    return Err(DurableTaskRefusal::InvalidTarget.into());
                }
                if seen.insert(run.id) {
                    checks.push(Check {
                        id: run.id,
                        name: run.name,
                        app: run.app.map_or_else(String::new, |app| app.slug),
                        status: run.status,
                        conclusion: run.conclusion,
                    });
                } else if complete {
                    return Err(DurableTaskRefusal::StaleState.into());
                }
            }
            let count = u64::try_from(checks.len()).unwrap_or(u64::MAX);
            if complete && count > runs.total_count {
                return Err(DurableTaskRefusal::StaleState.into());
            }
            if count >= runs.total_count {
                return Ok(checks);
            }
            if !full {
                return Err(DurableTaskRefusal::StaleState.into());
            }
            page = page.saturating_add(1);
        }
    }
}

#[cfg(test)]
#[path = "status_tests.rs"]
mod tests;
