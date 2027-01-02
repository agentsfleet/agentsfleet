//! Synthetic GitHub responses and expected check results for status tests.

use super::{Check, HEAD, INSTALLATION, Reply, Snapshot};
use crate::durable_task::github::BoundPr;
use serde_json::{Value, json};

pub(super) fn target() -> BoundPr {
    BoundPr {
        repository: "example/linkwarden".to_owned(),
        repository_id: 42,
        installation_id: INSTALLATION,
        number: 12,
        branch: "repair".to_owned(),
        base: "main".to_owned(),
        head: HEAD.to_owned(),
        tree: "2222222222222222222222222222222222222222".to_owned(),
        url: "https://github.com/example/linkwarden/pull/12".to_owned(),
    }
}

pub(super) fn check(id: u64, app: &str, status: &str, conclusion: Option<&str>) -> Check {
    Check {
        id,
        name: format!("check-{id}"),
        app: app.to_owned(),
        status: status.to_owned(),
        conclusion: conclusion.map(str::to_owned),
    }
}

pub(super) fn snapshot(open: bool, head: &str, checks: Vec<Check>) -> Snapshot {
    Snapshot {
        open,
        head: head.to_owned(),
        checks,
    }
}

/// The open pull request on `repair` into `main`, with `number` as its number.
pub(super) fn pull(number: u32) -> Value {
    pull_state(number, HEAD, "open", false)
}

pub(super) fn pull_state(number: u32, head: &str, state: &str, merged: bool) -> Value {
    json!({
        "number": number,
        "state": state,
        "merged": merged,
        "head": {"sha": head, "ref": "repair", "repo": {"id": 42, "full_name": "example/linkwarden"}},
        "base": {"sha": "3333333333333333333333333333333333333333", "ref": "main",
            "repo": {"id": 42, "full_name": "Example/Linkwarden"}},
    })
}

pub(super) fn run(id: u64, app: &str, head: &str, status: &str, conclusion: Option<&str>) -> Value {
    json!({
        "id": id,
        "name": format!("check-{id}"),
        "head_sha": head,
        "status": status,
        "conclusion": conclusion,
        "app": {"slug": app},
    })
}

pub(super) fn dep(head: &str, checks: Vec<Check>) -> af_wire::durable_task::DurableTaskDependency {
    af_wire::durable_task::DurableTaskDependency {
        active: false,
        head: head.to_owned(),
        checks,
        updated_at: af_core::clock::now(),
    }
}

/// Runs `first` to `last`, each a completed success, of `total`.
pub(super) fn page(total: u64, runs: std::ops::RangeInclusive<u64>) -> Reply {
    let runs: Vec<Value> = runs
        .map(|id| run(id, "github-actions", HEAD, "completed", Some("success")))
        .collect();
    Reply::json(&json!({"total_count": total, "check_runs": runs}))
}

pub(super) fn legacy() -> Vec<Check> {
    vec![
        Check {
            id: 41,
            name: "ci/circleci".to_owned(),
            app: String::new(),
            status: "completed".to_owned(),
            conclusion: Some("success".to_owned()),
        },
        Check {
            id: 42,
            name: "ci/buildkite".to_owned(),
            app: String::new(),
            status: "in_progress".to_owned(),
            conclusion: None,
        },
        Check {
            id: 43,
            name: "ci/jenkins".to_owned(),
            app: String::new(),
            status: "completed".to_owned(),
            conclusion: Some("failure".to_owned()),
        },
    ]
}

pub(super) fn contexts(total: u64, id: u64, state: &str) -> Reply {
    status_page(total, id, &format!("ci/{id}"), state, state)
}

pub(super) fn status_page(
    total: u64,
    id: u64,
    context: &str,
    state: &str,
    aggregate: &str,
) -> Reply {
    Reply::json(
        &json!({"sha":HEAD, "total_count":total, "state": aggregate, "statuses":[
            {"id":id, "context":context, "state":state}
        ]}),
    )
}
