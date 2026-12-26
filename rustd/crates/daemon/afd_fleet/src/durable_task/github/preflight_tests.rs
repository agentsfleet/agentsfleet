//! A bound pull request stays inside the fleet's repository binding, and is
//! re-read unchanged before anything is written to it.

#![expect(
    clippy::expect_used,
    reason = "a fixture definition or target the test builds fails the test loudly"
)]

use serde_json::json;

use crate::{
    Result,
    durable_task::{
        DurableTaskRefusal,
        github::{
            BoundPr,
            double::{INSTALLATION, Origin, Reply},
        },
    },
    error::ErrorKind,
};

const HEAD: &str = "1111111111111111111111111111111111111111";

fn target() -> BoundPr {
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

fn refusal<T>(result: Result<T>) -> Option<DurableTaskRefusal> {
    match result.err()?.kind() {
        ErrorKind::DurableTaskRefused { reason } => Some(*reason),
        _ => None,
    }
}

/// The open pull request from `repair` into `main` at `head`.
fn pull(head: &str) -> serde_json::Value {
    json!({
        "number": 12, "state": "open", "merged": false,
        "head": {"sha": head, "ref": "repair",
            "repo": {"id": 42, "full_name": "example/linkwarden", "default_branch": "main"}},
        "base": {"sha": "3333333333333333333333333333333333333333", "ref": "main",
            "repo": {"id": 42, "full_name": "example/linkwarden", "default_branch": "main"}},
    })
}

// Value: protects=nothing is written to a pull request whose branch was
// protected or moved after binding; fails_when=the protected or head comparison
// is dropped from the re-read; why_new=the stale refusal had no case; seam=the
// re-read over a scripted TLS origin, through the production session;
// no_claim=the head commit read that follows a matching branch.
#[tokio::test]
async fn a_branch_protected_or_moved_since_binding_is_stale() {
    let moved = "4444444444444444444444444444444444444444";
    for (pull_head, protected, branch_head) in [(HEAD, true, HEAD), (moved, false, moved)] {
        let origin = Origin::start(vec![
            Reply::json(&pull(pull_head)),
            Reply::json(&json!({"protected": protected, "commit": {"sha": branch_head}})),
        ])
        .await;
        let verdict = target().verify(&origin.session(false)).await;
        assert_eq!(refusal(verdict), Some(DurableTaskRefusal::StaleState));
        assert_eq!(
            origin.requests(),
            vec![
                "GET /repos/example/linkwarden/pulls/12".to_owned(),
                "GET /repos/example/linkwarden/branches/repair".to_owned(),
            ],
            "nothing more is read once the branch is stale"
        );
    }
}

#[tokio::test]
async fn unchanged_branch_verifies_and_mismatched_live_commit_is_invalid() {
    let current = Origin::start(vec![
        Reply::json(&pull(HEAD)),
        Reply::json(&json!({"protected": false, "commit": {"sha": HEAD}})),
    ])
    .await;
    target()
        .verify(&current.session(false))
        .await
        .expect("unchanged branch verifies");

    // Bound by its identifier, a repository keeps its task when it is renamed.
    let mut renamed = pull(HEAD);
    let name = renamed.pointer_mut("/base/repo/full_name");
    *name.expect("the base repository's name") = json!("example/renamed");
    let renamed = Origin::start(vec![
        Reply::json(&renamed),
        Reply::json(&json!({"protected": false, "commit": {"sha": HEAD}})),
    ])
    .await;
    target()
        .verify(&renamed.session(false))
        .await
        .expect("a renamed repository verifies");

    let moved = "4444444444444444444444444444444444444444";
    let mismatch = Origin::start(vec![
        Reply::json(&pull(moved)),
        Reply::json(&json!({"protected": false, "commit": {"sha": moved}})),
        Reply::json(&json!({
            "sha": HEAD,
            "tree": {"sha": "5555555555555555555555555555555555555555"}
        })),
    ])
    .await;
    assert_eq!(
        refusal(target().live_head(&mismatch.session(false)).await),
        Some(DurableTaskRefusal::InvalidTarget)
    );
}
