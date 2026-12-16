//! A head observation: the bound pull request must still be the one recorded,
//! and every check run any app posted on its head is reported as it stands.

use serde_json::{Value, json};

use super::{Check, Snapshot};
use crate::{
    Result,
    durable_task::{
        DurableTaskRefusal,
        github::{
            BoundPr,
            double::{INSTALLATION, Origin, Reply, credential},
            http::Session,
        },
    },
    error::ErrorKind,
};

const HEAD: &str = "1111111111111111111111111111111111111111";
const PULL: &str = "GET /repos/example/linkwarden/pulls/12";
const RUNS: &str = "GET /repos/example/linkwarden/commits/1111111111111111111111111111111111111111/check-runs?filter=latest&per_page=100";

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

fn check(id: u64, app: &str, status: &str, conclusion: Option<&str>) -> Check {
    Check {
        id,
        name: format!("check-{id}"),
        app: app.to_owned(),
        status: status.to_owned(),
        conclusion: conclusion.map(str::to_owned),
    }
}

fn snapshot(open: bool, head: &str, checks: Vec<Check>) -> Snapshot {
    Snapshot {
        open,
        head: head.to_owned(),
        checks,
    }
}

/// The open pull request on `repair` into `main`, with `number` as its number.
fn pull(number: u32) -> Value {
    json!({
        "number": number,
        "state": "open",
        "merged": false,
        "head": {"sha": HEAD, "ref": "repair", "repo": {"id": 42, "full_name": "example/linkwarden"}},
        "base": {"sha": "3333333333333333333333333333333333333333", "ref": "main",
            "repo": {"id": 42, "full_name": "Example/Linkwarden"}},
    })
}

fn run(id: u64, app: &str, head: &str, status: &str, conclusion: Option<&str>) -> Value {
    json!({
        "id": id,
        "name": format!("check-{id}"),
        "head_sha": head,
        "status": status,
        "conclusion": conclusion,
        "app": {"slug": app},
    })
}

fn refusal<T>(result: Result<T>) -> Option<DurableTaskRefusal> {
    match result.err()?.kind() {
        ErrorKind::DurableTaskRefused { reason } => Some(*reason),
        _ => None,
    }
}

#[test]
fn wait_settles_on_all_completed_or_any_failed_check_on_open_bound_head() {
    let target = target();
    let all_done = snapshot(
        true,
        HEAD,
        vec![
            check(1, "github-actions", "completed", Some("success")),
            check(2, "vercel", "completed", Some("success")),
        ],
    );
    let fail_fast = snapshot(
        true,
        HEAD,
        vec![
            check(1, "github-actions", "completed", Some("failure")),
            check(2, "greptile-apps", "in_progress", None),
        ],
    );
    assert!(all_done.wait_settled(&target));
    assert!(fail_fast.wait_settled(&target));

    for waiting in [
        snapshot(
            true,
            HEAD,
            vec![
                check(1, "github-actions", "completed", Some("success")),
                check(2, "greptile-apps", "in_progress", None),
            ],
        ),
        snapshot(false, HEAD, all_done.checks.clone()),
        snapshot(
            true,
            "4444444444444444444444444444444444444444",
            all_done.checks,
        ),
        snapshot(true, HEAD, Vec::new()),
    ] {
        assert!(!waiting.wait_settled(&target), "{waiting:?}");
    }
}

#[test]
fn same_settlement_is_order_independent_and_ignores_sibling_passes_after_failure() {
    use af_wire::durable_task::DurableTaskDependency;

    let target = target();
    let dep = |head: &str, checks: Vec<Check>| DurableTaskDependency {
        active: false,
        head: head.to_owned(),
        checks,
        updated_at: af_core::clock::now(),
    };
    let done_ab = snapshot(
        true,
        HEAD,
        vec![
            check(1, "github-actions", "completed", Some("success")),
            check(2, "vercel", "completed", Some("success")),
        ],
    );
    let prev_ba = dep(
        HEAD,
        vec![
            check(2, "vercel", "completed", Some("success")),
            check(1, "github-actions", "completed", Some("success")),
        ],
    );
    assert!(done_ab.same_settlement(&target, Some(&prev_ba)));
    assert!(!done_ab.same_settlement(&target, None));
    assert!(!done_ab.same_settlement(&target, Some(&dep("9".repeat(40).as_str(), prev_ba.checks))));

    // Early failure followed by sibling check finishing green keeps the exact same failing signature.
    let prev_early_fail = dep(
        HEAD,
        vec![
            check(1, "github-actions", "completed", Some("failure")),
            check(2, "vercel", "in_progress", None),
        ],
    );
    let after_sibling_pass = snapshot(
        true,
        HEAD,
        vec![
            check(1, "github-actions", "completed", Some("failure")),
            check(2, "vercel", "completed", Some("success")),
        ],
    );
    assert!(after_sibling_pass.same_settlement(&target, Some(&prev_early_fail)));

    // A new check rerun ID produces a new settlement edge.
    let rerun_fail = snapshot(
        true,
        HEAD,
        vec![check(99, "github-actions", "completed", Some("failure"))],
    );
    assert!(!rerun_fail.same_settlement(&target, Some(&prev_early_fail)));

    // Unsettled snapshot never counts as same_settlement.
    let unsettled = snapshot(
        true,
        HEAD,
        vec![check(1, "github-actions", "in_progress", None)],
    );
    assert!(!unsettled.same_settlement(&target, Some(&prev_early_fail)));
    assert_eq!(Snapshot::settlement_signature(&[]), None);
    assert_eq!(Snapshot::settlement_signature(&unsettled.checks), None);
}

#[tokio::test]
async fn a_session_for_another_installation_or_a_publisher_reads_nothing() {
    let origin = Origin::start(Vec::new()).await;
    let other = Session::new(&origin.client, credential(), INSTALLATION + 1, true);

    assert_eq!(
        refusal(other.status(&target()).await),
        Some(DurableTaskRefusal::InvalidTarget)
    );
    assert_eq!(
        refusal(origin.session(false).status(&target()).await),
        Some(DurableTaskRefusal::InvalidTarget)
    );
    assert_eq!(origin.requests(), Vec::<String>::new());
}

#[tokio::test]
async fn a_pull_request_that_is_no_longer_the_bound_one_is_an_invalid_target() {
    let origin = Origin::start(vec![Reply::json(&pull(13))]).await;

    assert_eq!(
        refusal(origin.session(true).status(&target()).await),
        Some(DurableTaskRefusal::InvalidTarget)
    );
    assert_eq!(origin.requests(), [PULL]);
}

#[tokio::test]
async fn an_incomplete_run_listing_is_an_invalid_target() {
    let origin = Origin::start(vec![
        Reply::json(&pull(12)),
        Reply::json(&json!({"total_count": 2, "check_runs": [
            run(7, "github-actions", HEAD, "completed", Some("success")),
        ]})),
    ])
    .await;

    assert_eq!(
        refusal(origin.session(true).status(&target()).await),
        Some(DurableTaskRefusal::InvalidTarget)
    );
    assert_eq!(origin.requests(), [PULL, RUNS]);
}

#[tokio::test]
async fn a_run_for_another_head_is_an_invalid_target() {
    let origin = Origin::start(vec![
        Reply::json(&pull(12)),
        Reply::json(&json!({"total_count": 1, "check_runs": [
            run(7, "github-actions", "5555555555555555555555555555555555555555", "completed", Some("success")),
        ]})),
    ])
    .await;

    assert_eq!(
        refusal(origin.session(true).status(&target()).await),
        Some(DurableTaskRefusal::InvalidTarget)
    );
    assert_eq!(origin.requests(), [PULL, RUNS]);
}

/// Actions, Vercel and Greptile each posted a run on the head; all three are
/// reported, with the app that posted each.
#[tokio::test]
async fn every_apps_check_run_on_the_head_is_reported() {
    let origin = Origin::start(vec![
        Reply::json(&pull(12)),
        Reply::json(&json!({"total_count": 3, "check_runs": [
            run(7, "github-actions", HEAD, "completed", Some("failure")),
            run(8, "vercel", HEAD, "completed", Some("success")),
            run(9, "greptile-apps", HEAD, "in_progress", None),
        ]})),
    ])
    .await;

    let observed = origin.session(true).status(&target()).await.ok();

    assert_eq!(
        observed,
        Some(Snapshot {
            open: true,
            head: HEAD.to_owned(),
            checks: vec![
                check(7, "github-actions", "completed", Some("failure")),
                check(8, "vercel", "completed", Some("success")),
                check(9, "greptile-apps", "in_progress", None),
            ],
        })
    );
    assert_eq!(origin.requests(), [PULL, RUNS]);
}
