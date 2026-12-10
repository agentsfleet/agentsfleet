//! One atomic expected-head commit, with history-based lost-ack reconciliation.

use super::{BoundPr, http::Session, preflight::LiveHead, tree};
use crate::{Result, durable_task::DurableTaskRefusal};
use af_wire::durable_task::DurableTaskEffectInput;
use serde_json::{Value, json};

const MUTATION: &str = "mutation($input:CreateCommitOnBranchInput!){createCommitOnBranch(input:$input){commit{oid tree{oid} parents(first:2){nodes{oid}}}}}";
/// The start of GitHub's message when `expectedHeadOid` is not the branch's head.
const EXPECTED_HEAD: &str = "Expected branch to point to";
const HISTORY: &str = "query($owner:String!,$name:String!,$branch:String!){repository(owner:$owner,name:$name){databaseId ref(qualifiedName:$branch){target{...on Commit{history(first:50){nodes{oid message tree{oid} parents(first:2){nodes{oid}}}}}}}}}";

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
}

pub(in crate::durable_task) enum Reconciled {
    Confirmed(String),
    Unknown,
}

/// Exact receipt evidence shared by immediate and recovery reconciliation.
#[derive(Clone, Copy)]
pub(in crate::durable_task) struct ReceiptIdentity<'a> {
    pub effect: &'a str,
    pub head: &'a str,
    pub tree: &'a str,
}

impl Session<'_> {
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
        if head_moved(&response) {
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

    pub(in crate::durable_task) async fn reconcile(
        &self,
        target: &BoundPr,
        effect: &str,
        head: &str,
        tree: &str,
    ) -> Result<Reconciled> {
        self.reconcile_locator(
            &target.repository,
            &target.branch,
            target.repository_id,
            target.installation_id,
            ReceiptIdentity { effect, head, tree },
        )
        .await
    }

    pub(in crate::durable_task) async fn reconcile_locator(
        &self,
        repository: &str,
        branch: &str,
        repository_id: u64,
        installation_id: u64,
        receipt: ReceiptIdentity<'_>,
    ) -> Result<Reconciled> {
        let ReceiptIdentity { effect, head, tree } = receipt;
        if self.installation_id != installation_id {
            return Err(DurableTaskRefusal::InvalidTarget.into());
        }
        let (owner, name) = repository
            .split_once('/')
            .ok_or(DurableTaskRefusal::InvalidTarget)?;
        let response: Value = self
            .post(
                "graphql",
                &json!({"query":HISTORY,"variables":{
                    "owner":owner,"name":name,"branch":format!("refs/heads/{branch}")
                }}),
            )
            .await?;
        if response.get("errors").is_some()
            || response
                .pointer("/data/repository/databaseId")
                .and_then(Value::as_u64)
                != Some(repository_id)
        {
            return Err(DurableTaskRefusal::EffectUncertain.into());
        }
        let history = response
            .pointer("/data/repository/ref/target/history/nodes")
            .and_then(Value::as_array)
            .ok_or(DurableTaskRefusal::EffectUncertain)?;
        for commit in history {
            if commit
                .get("message")
                .and_then(Value::as_str)
                .is_some_and(|message| message.lines().any(|line| line == marker(effect)))
            {
                if !matches(commit, head, tree) {
                    return Ok(Reconciled::Unknown);
                }
                return Ok(Reconciled::Confirmed(
                    commit
                        .get("oid")
                        .and_then(Value::as_str)
                        .ok_or(DurableTaskRefusal::EffectUncertain)?
                        .to_owned(),
                ));
            }
        }
        // Absence cannot prove non-publication: a human may already have
        // force-pushed away a successful commit. Never authorize a blind retry.
        Ok(Reconciled::Unknown)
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

/// Whether GitHub refused the mutation because the branch no longer points at
/// `expectedHeadOid`. That answer is definite: no commit was written. Any
/// other error, a timeout or a 5xx leaves the outcome unknown.
fn head_moved(response: &Value) -> bool {
    let committed = response
        .pointer("/data/createCommitOnBranch")
        .is_some_and(|mutation| !mutation.is_null());
    let errors = response.get("errors").and_then(Value::as_array);
    !committed
        && errors.is_some_and(|errors| {
            !errors.is_empty()
                && errors.iter().all(|error| {
                    error.get("path") == Some(&json!(["createCommitOnBranch"]))
                        && error
                            .get("message")
                            .and_then(Value::as_str)
                            .is_some_and(|message| message.starts_with(EXPECTED_HEAD))
                })
        })
}

#[cfg(test)]
#[path = "publish_tests.rs"]
mod tests;
