//! Targets come from an exact human-assigned PR inside the fleet's approved GitHub scope.

use super::{
    BoundPr, Github,
    http::{Session, path},
    types::Object,
};
use crate::{
    Result,
    durable_task::{DurableTaskRefusal, DurableTaskRun},
};
use af_fleet_runtime::config::{Access, RepositoryBinding, RepositoryPublication};
use serde::Deserialize;

#[derive(Deserialize)]
struct Repository {
    id: u64,
    full_name: String,
    default_branch: String,
}
#[derive(Deserialize)]
struct Endpoint {
    #[serde(rename = "ref")]
    name: String,
    sha: String,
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
struct Branch {
    protected: bool,
    commit: Object,
}

impl Github {
    pub(in crate::durable_task) async fn prepare(
        &self,
        run: DurableTaskRun<'_>,
        binding: Option<&RepositoryBinding>,
        repository: &str,
        number: u32,
    ) -> Result<BoundPr> {
        let binding = binding.ok_or(DurableTaskRefusal::InvalidTarget)?;
        if binding.publication() != RepositoryPublication::ExistingPr
            || binding.access() != Access::Write
            || !binding
                .repositories()
                .iter()
                .any(|allowed| allowed.eq_ignore_ascii_case(repository))
        {
            return Err(DurableTaskRefusal::InvalidTarget.into());
        }
        let url = format!("https://github.com/{repository}/pull/{number}");
        let session = self.read_session(run, repository).await?;
        let (owner, name) = repository
            .split_once('/')
            .ok_or(DurableTaskRefusal::InvalidTarget)?;
        let pr: PullRequest = session
            .get(&path(&[
                "repos",
                owner,
                name,
                "pulls",
                &number.to_string(),
            ])?)
            .await?;
        // The pull request's own base: the person named the pull request, and
        // its base is part of it.
        check(&pr, repository, None)?;
        let branch: Branch = session
            .get(&path(&["repos", owner, name, "branches", &pr.head.name])?)
            .await?;
        if branch.protected || branch.commit.sha != pr.head.sha {
            return Err(DurableTaskRefusal::InvalidTarget.into());
        }
        let commit: super::types::Commit = session
            .get(&path(&[
                "repos",
                owner,
                name,
                "git",
                "commits",
                &pr.head.sha,
            ])?)
            .await?;
        if commit.sha != pr.head.sha {
            return Err(DurableTaskRefusal::InvalidTarget.into());
        }
        Ok(BoundPr {
            repository: pr.base.repo.full_name,
            repository_id: pr.base.repo.id,
            installation_id: session.installation_id,
            number,
            branch: pr.head.name,
            base: pr.base.name,
            head: pr.head.sha,
            tree: commit.tree.sha,
            url,
        })
    }
}

/// Refuses a pull request that is not an open, same-repository one with a
/// head of its own; `base`, once bound, refuses a retargeted pull request.
fn check(pr: &PullRequest, repository: &str, base: Option<&str>) -> Result<()> {
    if pr.number == 0
        || pr.state != "open"
        || pr.merged
        || pr.head.repo.id != pr.base.repo.id
        || !pr.base.repo.full_name.eq_ignore_ascii_case(repository)
        || base.is_some_and(|bound| pr.base.name != bound)
        || pr.head.name == pr.base.name
        || pr.head.name == pr.base.repo.default_branch
    {
        return Err(DurableTaskRefusal::InvalidTarget.into());
    }
    Ok(())
}

impl BoundPr {
    /// Whether the target still lies inside `binding`, the fleet's approved
    /// GitHub scope as it stands now.
    pub(in crate::durable_task) fn within(
        &self,
        binding: Option<&RepositoryBinding>,
    ) -> Result<()> {
        let binding = binding.ok_or(DurableTaskRefusal::InvalidTarget)?;
        if binding.publication() != RepositoryPublication::ExistingPr
            || binding.access() != Access::Write
            || !binding
                .repositories()
                .iter()
                .any(|repository| repository.eq_ignore_ascii_case(&self.repository))
        {
            return Err(DurableTaskRefusal::InvalidTarget.into());
        }
        Ok(())
    }

    pub(super) async fn verify(&self, session: &Session<'_>) -> Result<()> {
        let (owner, name) = self
            .repository
            .split_once('/')
            .ok_or(DurableTaskRefusal::InvalidTarget)?;
        let pr: PullRequest = session
            .get(&path(&[
                "repos",
                owner,
                name,
                "pulls",
                &self.number.to_string(),
            ])?)
            .await?;
        check(&pr, &self.repository, Some(&self.base))?;
        let branch: Branch = session
            .get(&path(&["repos", owner, name, "branches", &self.branch])?)
            .await?;
        if pr.head.name != self.branch
            || pr.base.repo.id != self.repository_id
            || session.installation_id != self.installation_id
            || branch.protected
            || pr.head.sha != self.head
            || branch.commit.sha != self.head
        {
            return Err(DurableTaskRefusal::StaleState.into());
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "preflight_tests.rs"]
mod tests;
