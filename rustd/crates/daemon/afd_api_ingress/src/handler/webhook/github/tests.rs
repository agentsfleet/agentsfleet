//! The classification decisions, against deliveries GitHub actually sends.
//!
//! Drives the fixture corpus rather than hand-built JSON: the point of the
//! digest is that it reads a real eighty-field payload, and a fixture written
//! to match the reader proves nothing about that.

#![expect(
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::needless_pass_by_value,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use super::{Ingest, Policy, REASON_MISSING_REPOSITORY, classify};

/// The header GitHub names a workflow run in.
pub(super) const EVENT_WORKFLOW_RUN: &str = "workflow_run";

/// The header GitHub names a pull request in.
const EVENT_PULL_REQUEST: &str = "pull_request";

/// A fixed receipt instant, so a digest is byte-comparable across runs.
///
/// 2026-08-26T12:00:00Z.
pub(super) const RECEIVED_AT: jiff::Timestamp = jiff::Timestamp::constant(1_787_745_600, 0);

/// A failed run — the delivery that wakes a fleet.
pub(super) const RUN_FAILURE: &str = crate::test_util::GITHUB_RUN_FAILURE;

/// A `ping` — the delivery GitHub sends when a hook is first created.
const PING_DELIVERY: &str = crate::test_util::GITHUB_PING;

/// The same run, green.
const RUN_SUCCESS: &str = crate::test_util::GITHUB_RUN_SUCCESS;

fn accepted(ingest: Ingest) -> String {
    match ingest {
        Ingest::Accept(body) => body,
        Ingest::Ignore(reason) => panic!("classified as ignored ({reason}), not accepted"),
        Ingest::Unsupported => panic!("classified as unsupported, not accepted"),
    }
}

fn ignored(ingest: Ingest) -> &'static str {
    match ingest {
        Ingest::Ignore(reason) => reason,
        Ingest::Accept(_) => panic!("classified as accepted, not ignored"),
        Ingest::Unsupported => panic!("classified as unsupported, not ignored"),
    }
}

#[test]
fn a_failed_run_becomes_the_digest_a_fleet_reasons_over() {
    let ingest = classify(
        Policy::Manual,
        EVENT_WORKFLOW_RUN,
        RUN_FAILURE.as_bytes(),
        RECEIVED_AT,
    )
    .expect("a delivery GitHub sent");

    let digest: serde_json::Value =
        serde_json::from_str(&accepted(ingest)).expect("the digest is JSON");
    let object = digest.as_object().expect("an object");

    // A digest that grew a field would be an eighty-field payload leaking into
    // a prompt one release at a time. The count is the guard.
    assert_eq!(
        object.len(),
        9,
        "keys: {:?}",
        object.keys().collect::<Vec<_>>()
    );
    // Field NAMES are what a fleet's prose reads.
    assert_eq!(digest["conclusion"], "failure");
    assert_eq!(digest["repo"], "example/platform");
    assert_eq!(digest["head_branch"], "main");
    assert_eq!(digest["received_at"], "2026-08-26T12:00:00Z");
    assert!(digest.get("run_url").is_some());
    assert!(digest.get("head_sha").is_some());
    assert!(digest.get("workflow_name").is_some());
    assert!(digest.get("run_id").is_some());
    assert!(digest.get("attempt").is_some());
    // A run with no stated attempt defaults to the first (1, not 0).
    assert_eq!(super::payload::one(), 1);
}

#[test]
fn ignored_deliveries_report_their_reason() {
    const MANUAL_ONLY: &[Policy] = &[Policy::Manual];
    const BOTH_POLICIES: &[Policy] = &[Policy::Manual, Policy::AppIngress];

    // Ordering matters: a failed run on a repair branch reports the loop before
    // its conclusion is read, and a delivery naming no repository is dropped
    // before any per-event branch runs.
    let repair_run = RUN_FAILURE.replace("\"main\"", "\"agentsfleet-repair/run-1\"");
    let in_progress_run = RUN_FAILURE.replace("\"completed\"", "\"in_progress\"");
    let repair_pr =
        pull_request_body("opened").replace("\"feature\"", "\"agentsfleet-repair/run-1\"");
    let mut without_repo: serde_json::Value =
        serde_json::from_str(RUN_FAILURE).expect("the fixture is JSON");
    without_repo
        .as_object_mut()
        .expect("a delivery is an object")
        .remove("repository");
    let missing_repo = serde_json::to_vec(&without_repo).expect("the edited delivery encodes");

    for (label, policies, event, body, reason) in [
        (
            "green workflow run",
            MANUAL_ONLY,
            EVENT_WORKFLOW_RUN,
            RUN_SUCCESS.as_bytes(),
            "non_failure_conclusion",
        ),
        (
            "repair branch workflow run",
            MANUAL_ONLY,
            EVENT_WORKFLOW_RUN,
            repair_run.as_bytes(),
            "repair_branch",
        ),
        (
            "in-progress workflow run",
            MANUAL_ONLY,
            EVENT_WORKFLOW_RUN,
            in_progress_run.as_bytes(),
            "non_completed_action",
        ),
        (
            "repair branch pull request",
            BOTH_POLICIES,
            EVENT_PULL_REQUEST,
            repair_pr.as_bytes(),
            "repair_branch",
        ),
        (
            "delivery naming no repository",
            BOTH_POLICIES,
            EVENT_WORKFLOW_RUN,
            missing_repo.as_slice(),
            REASON_MISSING_REPOSITORY,
        ),
    ] {
        for &policy in policies {
            let ingest = classify(policy, event, body, RECEIVED_AT).expect("readable");
            assert_eq!(ignored(ingest), reason, "{label} ({policy:?})");
        }
    }
}

#[test]
fn an_event_this_daemon_serves_no_rule_for_is_unsupported_not_malformed() {
    // A `ping` is a real delivery GitHub sends on every hook creation.
    // Answering it as a bad body would make an operator think their signature
    // was wrong.
    let ingest = classify(
        Policy::Manual,
        "ping",
        PING_DELIVERY.as_bytes(),
        RECEIVED_AT,
    )
    .expect("a ping is readable");

    assert!(matches!(ingest, Ingest::Unsupported));
}

#[test]
fn a_body_that_is_not_the_event_its_header_claims_is_an_error() {
    // Never silently unsupported: one is the sender's fault and answers
    // UZ-WH-002, the other is this daemon having no rule.
    let failed = classify(
        Policy::Manual,
        EVENT_PULL_REQUEST,
        b"{\"nonsense\":true}",
        RECEIVED_AT,
    );

    assert!(
        failed.is_err(),
        "a body that is not the event its header claims is the sender's own \
         bug, and must surface as UZ-WH-002 rather than as an unsupported event"
    );
}

#[test]
fn the_two_policies_differ_only_on_the_pull_request_action() {
    // The divergence `Policy` names. A `labeled` pull request is noise to a
    // directly-addressed fleet and is real traffic to a subscription that
    // asked for pull_request events.
    let body = pull_request_body("labeled");

    assert_eq!(
        ignored(
            classify(
                Policy::Manual,
                EVENT_PULL_REQUEST,
                body.as_bytes(),
                RECEIVED_AT
            )
            .expect("readable")
        ),
        "uninteresting_action"
    );
    let widened = classify(
        Policy::AppIngress,
        EVENT_PULL_REQUEST,
        body.as_bytes(),
        RECEIVED_AT,
    )
    .expect("readable");
    assert!(matches!(widened, Ingest::Accept(_)));
}

#[test]
fn an_opened_pull_request_carries_the_twelve_field_digest() {
    let ingest = classify(
        Policy::Manual,
        EVENT_PULL_REQUEST,
        pull_request_body("opened").as_bytes(),
        RECEIVED_AT,
    )
    .expect("readable");
    let digest: serde_json::Map<String, serde_json::Value> =
        serde_json::from_str(&accepted(ingest)).expect("an object");

    assert_eq!(
        digest.len(),
        12,
        "keys: {:?}",
        digest.keys().collect::<Vec<_>>()
    );
    assert_eq!(digest["action"], "opened");
    assert_eq!(digest["repo"], "example/platform");
    assert_eq!(digest["number"], 7);
    assert_eq!(digest["head_ref"], "feature");
    assert_eq!(digest["base_ref"], "main");
    assert_eq!(digest["state"], "open");
    assert_eq!(digest["author"], "octocat");
    assert_eq!(digest["draft"], false);
}

/// A pull-request delivery shaped exactly as github.com sends one.
///
/// Every field GitHub populates is present, including the ones no reader
/// declares: the digest is only reachable if a REAL delivery deserializes, so
/// an abridged fixture would prove the reader works on input GitHub never
/// sends.
const PULL_REQUEST_DELIVERY: &str = crate::test_util::GITHUB_PULL_REQUEST;

/// That delivery at `action`.
fn pull_request_body(action: &str) -> String {
    PULL_REQUEST_DELIVERY.replace("__ACTION__", action)
}

#[test]
fn an_actor_missing_a_field_no_reader_declares_still_reads() {
    // The retired risk. The SDK this replaced typed the actor with nine
    // required `*_url` fields, so a correctly-signed delivery omitting ONE
    // earned a 4xx. The actor's type now declares `login` alone, and the
    // delivery reads with its author intact.
    let body = pull_request_body("opened").replace(
        "\"gists_url\": \"https://api.github.com/users/octocat/gists{/gist_id}\",\n      ",
        "",
    );
    assert!(!body.contains("gists_url"), "the fixture lost the field");

    let ingest = classify(
        Policy::Manual,
        EVENT_PULL_REQUEST,
        body.as_bytes(),
        RECEIVED_AT,
    )
    .expect("an unread field cannot refuse a delivery");
    let digest: serde_json::Value =
        serde_json::from_str(&accepted(ingest)).expect("the digest is JSON");

    assert_eq!(digest["author"], "octocat");
}

#[test]
fn issue_comment_accepts_human_comments_and_ignores_edits() {
    let base = |action: &str| {
        serde_json::json!({
            "action": action,
            "repository": { "full_name": "acme/web" },
            "issue": { "number": 42, "title": "Fix crash", "html_url": "https://github.com/acme/web/issues/42" },
            "comment": { "id": 7, "body": "Please investigate.", "user": { "login": "alice", "type": "User" } }
        })
        .to_string()
    };
    let created = classify(
        Policy::AppIngress,
        "issue_comment",
        base("created").as_bytes(),
        RECEIVED_AT,
    )
    .expect("human comment reads");
    let digest: serde_json::Value = serde_json::from_str(&accepted(created)).expect("digest json");
    assert_eq!(
        (
            digest["repo"].as_str(),
            digest["number"].as_i64(),
            digest["author"].as_str()
        ),
        (Some("acme/web"), Some(42), Some("alice"))
    );
    let edited = classify(
        Policy::AppIngress,
        "issue_comment",
        base("edited").as_bytes(),
        RECEIVED_AT,
    )
    .expect("edited comment reads");
    assert_eq!(ignored(edited), "uninteresting_action");
}
