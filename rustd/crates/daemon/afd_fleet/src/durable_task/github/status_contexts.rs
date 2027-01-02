//! Legacy commit statuses can coexist with GitHub check runs. A partial
//! listing cannot prove completion even if every visible status is green.

use super::{Check, Session, path};
use crate::{Result, durable_task::DurableTaskRefusal};
use serde::Deserialize;
use std::collections::BTreeSet;

#[derive(Clone, Copy, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
enum State {
    Success,
    Failure,
    Error,
    Pending,
}

#[derive(Deserialize)]
struct CombinedStatus {
    total_count: Option<usize>,
    state: Option<State>,
    sha: String,
    statuses: Vec<CommitStatus>,
}

#[derive(Deserialize)]
struct CommitStatus {
    id: u64,
    context: String,
    state: State,
}

impl From<CommitStatus> for Check {
    fn from(item: CommitStatus) -> Self {
        let (status, conclusion) = match item.state {
            State::Success => ("completed", Some("success")),
            State::Failure | State::Error => ("completed", Some("failure")),
            State::Pending => ("in_progress", None),
        };
        Self {
            id: item.id,
            name: item.context,
            app: String::new(),
            status: status.to_owned(),
            conclusion: conclusion.map(str::to_owned),
        }
    }
}

/// GitHub reports pending when no legacy status exists. In that case
/// independent check runs can still supply all the evidence for completion.
fn agrees(aggregate: Option<State>, checks: &[Check]) -> bool {
    if checks.is_empty() {
        return matches!(aggregate, None | Some(State::Pending | State::Success));
    }
    let observed = if checks
        .iter()
        .any(|row| row.conclusion.as_deref() == Some("failure"))
    {
        State::Failure
    } else if checks.iter().any(|row| row.status != "completed") {
        State::Pending
    } else {
        State::Success
    };
    aggregate == Some(observed)
}

impl Session<'_> {
    pub(super) async fn commit_statuses(
        &self,
        owner: &str,
        name: &str,
        head: &str,
        complete: bool,
    ) -> Result<Vec<Check>> {
        let path = path(&["repos", owner, name, "commits", head, "status"])?;
        let mut response: CombinedStatus = self.get(&path).await?;
        let expected = response.total_count;
        let aggregate = response.state;
        let mut checks = Vec::new();
        let mut ids = BTreeSet::new();
        let mut names = BTreeSet::new();
        let mut page = 1_u32;
        loop {
            if response.sha != head {
                return Err(DurableTaskRefusal::InvalidTarget.into());
            }
            if (complete && (expected.is_none() || response.state != aggregate))
                || response.total_count != expected
            {
                return Err(DurableTaskRefusal::StaleState.into());
            }
            let previous = checks.len();
            for item in response.statuses {
                if item.id == 0
                    || !ids.insert(item.id)
                    || !names.insert(item.context.to_lowercase())
                {
                    if complete {
                        return Err(DurableTaskRefusal::InvalidTarget.into());
                    }
                    continue;
                }
                checks.push(Check::from(item));
            }
            if expected.is_none_or(|count| count == checks.len()) {
                if complete && !agrees(aggregate, &checks) {
                    return Err(DurableTaskRefusal::StaleState.into());
                }
                return Ok(checks);
            }
            if checks.len() == previous || expected.is_some_and(|count| count < checks.len()) {
                return Err(DurableTaskRefusal::StaleState.into());
            }
            page = page.checked_add(1).ok_or(DurableTaskRefusal::StaleState)?;
            response = self.get(&format!("{path}?page={page}")).await?;
        }
    }
}
