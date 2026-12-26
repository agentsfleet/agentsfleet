//! One atomic expected-head commit, with history-based lost-ack reconciliation.

use super::{BoundPr, http::Session, preflight::LiveHead, tree};
use crate::{Result, durable_task::DurableTaskRefusal};
use af_wire::durable_task::DurableTaskEffectInput;
use jiff::Timestamp;
use serde_json::{Value, json};
use std::time::Duration;

const MUTATION: &str = "mutation($input:CreateCommitOnBranchInput!){createCommitOnBranch(input:$input){commit{oid tree{oid} parents(first:2){nodes{oid}}}}}";
/// The start of GitHub's message when `expectedHeadOid` is not the branch's head.
const EXPECTED_HEAD: &str = "Expected branch to point to";
/// The start of GitHub's message when it does not know what became of a request.
const UNSURE: &str = "Something went wrong";
/// Where GitHub looks for workflows, which need a permission of their own.
const WORKFLOWS: &str = ".github/workflows/";
/// What the fleet and a person read of a workflow file this installation may
/// not change.
const WORKFLOWS_WITHHELD: &str = "This change edits a workflow file, and the agentsfleet GitHub App does not have the Workflows permission for this account. An owner can allow it in GitHub: Settings, then GitHub Apps, then agentsfleet, then Configure. Nothing was published.";
/// The branch's commits since the publication was recorded, a hundred at a
/// time, which is GitHub's own page.
const HISTORY: &str = "query($owner:String!,$name:String!,$branch:String!,$since:GitTimestamp!,$after:String){repository(owner:$owner,name:$name){databaseId ref(qualifiedName:$branch){target{...on Commit{history(first:100,since:$since,after:$after){pageInfo{hasNextPage endCursor}nodes{oid message tree{oid} parents(first:2){nodes{oid}}}}}}}}}";
/// How far GitHub's clock may run behind ours: the drift its own documentation
/// allows a caller for.
const CLOCK_DRIFT: Duration = Duration::from_mins(1);

/// What GitHub answered a publication's mutation.
pub(in crate::durable_task) enum Published {
    /// The commit landed on the expected head.
    Committed(String),
    /// GitHub wrote nothing because the branch no longer points at the
    /// expected head; this is the head it points at now.
    Moved(LiveHead),
    /// GitHub wrote nothing for the same reason, and the live head could not
    /// be read back.
    Stale,
    /// GitHub wrote nothing for another reason: what the fleet and a person
    /// read of it, in GitHub's own words.
    Refused(String),
}

pub(in crate::durable_task) enum Reconciled {
    Confirmed(String),
    Unknown,
}

/// The exact evidence that a commit is one recorded publication.
#[derive(Clone, Copy)]
pub(in crate::durable_task) struct ReceiptIdentity<'a> {
    pub effect: &'a str,
    pub head: &'a str,
    pub tree: &'a str,
    /// When the publication was recorded, before any commit of it could exist.
    pub recorded_at: Timestamp,
}

impl Session<'_> {
    /// Why GitHub would refuse `input` whatever its content: it writes a
    /// workflow file, and the installation may not.
    pub(in crate::durable_task) fn withheld(
        &self,
        input: &DurableTaskEffectInput,
    ) -> Option<&'static str> {
        let writes_workflow = input
            .changes
            .iter()
            .any(|file| file.contents.is_some() && file.path.starts_with(WORKFLOWS));
        (writes_workflow && !self.edits_workflows()).then_some(WORKFLOWS_WITHHELD)
    }

    pub(in crate::durable_task) async fn prepare_tree(
        &self,
        target: &BoundPr,
        input: &garde::Valid<DurableTaskEffectInput>,
    ) -> Result<Option<LiveHead>> {
        if input.expected_head != target.head {
            return Err(DurableTaskRefusal::StaleState.into());
        }
        if let Some(moved) = target.live_head(self).await? {
            return Ok(Some(moved));
        }
        tree::reproduce(self, target, input).await?;
        Ok(None)
    }

    pub(in crate::durable_task) async fn publish(
        self,
        permit: crate::durable_task::effects::PublicationPermit<'_>,
    ) -> Result<Published> {
        let (effect, target, input) = permit.into_parts();
        if input.expected_head != target.head {
            return Err(DurableTaskRefusal::StaleState.into());
        }
        let additions: Vec<_> = input
            .changes
            .iter()
            .filter_map(|file| {
                file.contents
                    .as_ref()
                    .map(|contents| json!({"path":file.path,"contents":contents}))
            })
            .collect();
        let deletions: Vec<_> = input
            .changes
            .iter()
            .filter(|file| file.contents.is_none())
            .map(|file| json!({"path":file.path}))
            .collect();
        let response: Value = self.post("graphql", &json!({"query":MUTATION,"variables":{"input":{
            "branch":{"repositoryNameWithOwner":target.repository,"branchName":target.branch},
            "expectedHeadOid":input.expected_head,"clientMutationId":effect,
            "message":{"headline":"Continue the assigned repair","body":marker(&effect)},
            "fileChanges":{"additions":additions,"deletions":deletions}
        }}})).await?;
        if let Some(said) = refusal(&response) {
            if !said.starts_with(EXPECTED_HEAD) {
                let said = said.trim_end_matches('.');
                return Ok(Published::Refused(format!(
                    "GitHub refused this change: {said}. Nothing was published."
                )));
            }
            return Ok(match target.live_head(&self).await {
                Ok(Some(moved)) => Published::Moved(moved),
                Ok(None) | Err(_) => Published::Stale,
            });
        }
        let commit = response
            .pointer("/data/createCommitOnBranch/commit")
            .ok_or(DurableTaskRefusal::EffectUncertain)?;
        if response.get("errors").is_some()
            || !matches(commit, &input.expected_head, &input.tested_tree)
        {
            return Err(DurableTaskRefusal::EffectUncertain.into());
        }
        commit
            .get("oid")
            .and_then(Value::as_str)
            .map(|oid| Published::Committed(oid.to_owned()))
            .ok_or_else(|| DurableTaskRefusal::EffectUncertain.into())
    }

    /// Looks for the commit `receipt` describes on `target`'s branch, however
    /// many commits followed it: back to the head it was written on, or to the
    /// time it was recorded when that head is no longer on the branch.
    pub(in crate::durable_task) async fn reconcile(
        &self,
        target: &BoundPr,
        receipt: ReceiptIdentity<'_>,
    ) -> Result<Reconciled> {
        if self.installation_id != target.installation_id {
            return Err(DurableTaskRefusal::InvalidTarget.into());
        }
        let mut after = Value::Null;
        loop {
            let history = self.history(target, receipt.recorded_at, &after).await?;
            let commits = history
                .get("nodes")
                .and_then(Value::as_array)
                .ok_or(DurableTaskRefusal::EffectUncertain)?;
            for commit in commits {
                if let Some(found) = receipt.found_in(commit)? {
                    return Ok(found);
                }
            }
            after = match history.pointer("/pageInfo/endCursor") {
                Some(cursor) if history.pointer("/pageInfo/hasNextPage") == Some(&json!(true)) => {
                    cursor.clone()
                }
                // Absence cannot prove non-publication: a human may already have
                // force-pushed away a successful commit. Never authorize a blind
                // retry.
                _last => return Ok(Reconciled::Unknown),
            };
        }
    }

    /// One page of the branch's commits, newest first.
    async fn history(
        &self,
        target: &BoundPr,
        recorded_at: Timestamp,
        after: &Value,
    ) -> Result<Value> {
        let (owner, name) = target
            .repository
            .split_once('/')
            .ok_or(DurableTaskRefusal::InvalidTarget)?;
        let since = recorded_at
            .checked_sub(CLOCK_DRIFT)
            .unwrap_or(Timestamp::MIN)
            .to_string();
        let mut response: Value = self
            .query(&json!({"query":HISTORY,"variables":{
                "owner":owner,"name":name,"branch":format!("refs/heads/{}", target.branch),
                "since":since,"after":after
            }}))
            .await?;
        if response.get("errors").is_some()
            || response
                .pointer("/data/repository/databaseId")
                .and_then(Value::as_u64)
                != Some(target.repository_id)
        {
            return Err(DurableTaskRefusal::EffectUncertain.into());
        }
        response
            .pointer_mut("/data/repository/ref/target/history")
            .map(Value::take)
            .ok_or_else(|| DurableTaskRefusal::EffectUncertain.into())
    }
}

impl ReceiptIdentity<'_> {
    /// What `commit` says of this publication; none when it is another commit,
    /// newer than the head the publication was written on.
    fn found_in(&self, commit: &Value) -> Result<Option<Reconciled>> {
        let oid = commit.get("oid").and_then(Value::as_str);
        let marked = commit
            .get("message")
            .and_then(Value::as_str)
            .is_some_and(|message| message.lines().any(|line| line == marker(self.effect)));
        if !marked {
            // Nothing below its own parent can be the publication.
            return Ok((oid == Some(self.head)).then_some(Reconciled::Unknown));
        }
        if !matches(commit, self.head, self.tree) {
            return Ok(Some(Reconciled::Unknown));
        }
        let oid = oid.ok_or(DurableTaskRefusal::EffectUncertain)?;
        Ok(Some(Reconciled::Confirmed(oid.to_owned())))
    }
}

fn marker(effect: &str) -> String {
    format!("agentsfleet-effect:{effect}")
}

fn matches(commit: &Value, parent: &str, tree: &str) -> bool {
    commit.pointer("/tree/oid").and_then(Value::as_str) == Some(tree)
        && commit
            .pointer("/parents/nodes")
            .and_then(Value::as_array)
            .is_some_and(|parents| {
                matches!(parents.as_slice(), [only] if only.get("oid").and_then(Value::as_str) == Some(parent))
            })
}

/// Why GitHub wrote nothing, in its own words: it answered the mutation with
/// errors and no result. None when it wrote, or does not know whether it did.
fn refusal(response: &Value) -> Option<String> {
    let committed = response
        .pointer("/data/createCommitOnBranch")
        .is_some_and(|mutation| !mutation.is_null());
    let errors = response.get("errors")?.as_array()?;
    let said: Vec<&str> = errors
        .iter()
        .filter_map(|error| error.get("message")?.as_str())
        .collect();
    let unsure = said.len() != errors.len() || said.iter().any(|said| said.starts_with(UNSURE));
    (!committed && !unsure && !said.is_empty()).then(|| said.join("; "))
}

#[cfg(test)]
#[path = "publish_tests.rs"]
mod tests;
