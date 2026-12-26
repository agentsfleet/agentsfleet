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
const RUNS: &str = "GET /repos/example/linkwarden/commits/1111111111111111111111111111111111111111/check-runs?filter=latest&per_page=100&page=1";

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

fn dep(head: &str, checks: Vec<Check>) -> af_wire::durable_task::DurableTaskDependency {
    af_wire::durable_task::DurableTaskDependency {
        active: false,
        head: head.to_owned(),
        checks,
        updated_at: af_core::clock::now(),
    }
}

#[test]
fn same_settlement_is_order_independent_and_scoped_to_head() {
    let target = target();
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
    assert!(!done_ab.same_settlement(&target, Some(&dep(&"9".repeat(40), prev_ba.checks))));
}

#[test]
fn same_settlement_ignores_sibling_passes_after_failure_and_detects_reruns() {
    let target = target();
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

    let rerun_fail = snapshot(
        true,
        HEAD,
        vec![check(99, "github-actions", "completed", Some("failure"))],
    );
    assert!(!rerun_fail.same_settlement(&target, Some(&prev_early_fail)));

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

// Value: protects=a wait never settles on part of a head's checks, and a
// listing that moved while it was read is read again, not taken as a broken
// target; seam=a page that ends short of the total it names.
#[tokio::test]
async fn a_run_listing_that_ends_short_of_its_total_is_stale() {
    let origin = Origin::start(vec![
        Reply::json(&pull(12)),
        Reply::json(&json!({"total_count": 2, "check_runs": [
            run(7, "github-actions", HEAD, "completed", Some("success")),
        ]})),
    ])
    .await;

    assert_eq!(
        refusal(origin.session(true).status(&target()).await),
        Some(DurableTaskRefusal::StaleState)
    );
    assert_eq!(origin.requests(), [PULL, RUNS]);
}

/// Runs `first` to `last`, each a completed success, of `total`.
fn page(total: u64, runs: std::ops::RangeInclusive<u64>) -> Reply {
    let runs: Vec<Value> = runs
        .map(|id| run(id, "github-actions", HEAD, "completed", Some("success")))
        .collect();
    Reply::json(&json!({"total_count": total, "check_runs": runs}))
}

// Value: protects=a head with more than a hundred checks is read whole;
// fails_when=the task blocks past one page, or a check a new run pushed onto
// the next page is counted twice; seam=three pages, the third overlapping.
#[tokio::test]
async fn a_head_with_many_checks_is_read_page_by_page() {
    let origin = Origin::start(vec![
        Reply::json(&pull(12)),
        page(230, 1..=100),
        page(230, 101..=200),
        page(231, 200..=231),
    ])
    .await;

    let observed = origin.session(true).status(&target()).await.ok();

    let ids: Option<Vec<u64>> =
        observed.map(|snapshot| snapshot.checks.iter().map(|check| check.id).collect());
    assert_eq!(ids, Some((1..=231).collect()));
    let pages = [1, 2, 3].map(|page| RUNS.replace("&page=1", &format!("&page={page}")));
    let [first, second, third] = pages;
    assert_eq!(origin.requests(), [PULL.to_owned(), first, second, third]);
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

#[tokio::test]
async fn legacy_commit_statuses_are_read_when_check_runs_are_empty() {
    let status_path = format!("GET /repos/example/linkwarden/commits/{HEAD}/status");
    let origin = Origin::start(vec![
        Reply::json(&pull(12)),
        Reply::json(&json!({"total_count": 0, "check_runs": []})),
        Reply::json(&json!({
            "sha": HEAD,
            "statuses": [
                {"id": 41, "context": "ci/circleci", "state": "success"},
                {"id": 42, "context": "ci/buildkite", "state": "pending"},
                {"id": 43, "context": "ci/jenkins", "state": "error"},
                {"id": 0, "context": "ignored", "state": "success"},
            ],
        })),
    ])
    .await;

    let observed = origin.session(true).status(&target()).await.ok();
    assert_eq!(
        observed.map(|snapshot| snapshot.checks),
        Some(vec![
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
        ])
    );
    assert_eq!(origin.requests(), [PULL, RUNS, status_path.as_str()]);

    let mismatch = Origin::start(vec![
        Reply::json(&pull(12)),
        Reply::json(&json!({"total_count": 0, "check_runs": []})),
        Reply::json(&json!({"sha": "5555555555555555555555555555555555555555", "statuses": []})),
    ])
    .await;
    assert_eq!(
        refusal(mismatch.session(true).status(&target()).await),
        Some(DurableTaskRefusal::InvalidTarget)
    );
}
