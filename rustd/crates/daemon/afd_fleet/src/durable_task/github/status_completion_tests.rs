//! Completion must observe the entire check set on a still-open head.

use super::fixtures::{pull_state, status_page};
use super::{
    DurableTaskRefusal, HEAD, Origin, PULL, Reply, contexts, json, page, pull, refusal, target,
};

pub(super) async fn recheck_bound_pull() {
    let moved = pull_state(
        12,
        "2222222222222222222222222222222222222222",
        "open",
        false,
    );
    let closed = pull_state(12, HEAD, "closed", false);
    let merged = pull_state(12, HEAD, "open", true);
    for latest in [moved, closed, merged] {
        let origin = Origin::start(vec![
            Reply::json(&pull(12)),
            page(1, 1..=1),
            contexts(1, 41, "success"),
            Reply::json(&latest),
        ])
        .await;
        assert_eq!(
            refusal(origin.session(true).completion_status(&target()).await),
            Some(DurableTaskRefusal::StaleState)
        );
    }
}

// Value: protects=completion includes the last legacy status alongside checks;
// fails_when=a later failure disappears or a full green head can never finish;
// seam=two status pages, denied access, changed counts and repeated or missing identifiers.
#[tokio::test]
async fn completion_reads_every_legacy_context_before_accepting_green() {
    let status_path = format!("GET /repos/example/linkwarden/commits/{HEAD}/status?page=2");
    for state in ["success", "failure", "pending"] {
        let origin = Origin::start(vec![
            Reply::json(&pull(12)),
            page(1, 1..=1),
            status_page(2, 41, "ci/41", "success", state),
            contexts(2, 42, state),
            Reply::json(&pull(12)),
        ])
        .await;
        let result = origin.session(true).completion_status(&target()).await.ok();
        let checks = result.as_ref().map(|snapshot| &snapshot.checks);
        assert_eq!(checks.map(Vec::len), Some(3));
        let last = checks.and_then(|rows| rows.last());
        assert_eq!(
            last.and_then(|row| row.conclusion.as_deref()),
            (state != "pending").then_some(state)
        );
        assert!(origin.requests().contains(&status_path));
        assert_eq!(
            origin.requests().last().is_some_and(|line| line == PULL),
            state == "success"
        );
    }

    reject_changing_contexts().await;
    verify_context_totals().await;
    reject_unknown_states().await;
    reject_unreadable_statuses().await;
}

// A private installation can read green checks before its owner accepts
// Commit statuses. Neither a wait refresh nor a completion can use that subset.
async fn reject_unreadable_statuses() {
    for completing in [false, true] {
        let origin = Origin::start(vec![
            Reply::json(&pull(12)),
            page(1, 1..=1),
            Reply::status(403),
        ])
        .await;
        let session = origin.session(true);
        let result = if completing {
            session.completion_status(&target()).await
        } else {
            session.status(&target()).await
        };
        let code = result.as_ref().err().map(|error| error.code().as_str());
        assert_eq!(code, Some("UZ-DT-010"));
        assert!(matches!(
            result.as_ref().err().map(crate::Error::kind),
            Some(super::ErrorKind::DurableTaskRemoteStatus { status: 403 })
        ));
        assert_eq!(
            origin.requests().last(),
            Some(&format!(
                "GET /repos/example/linkwarden/commits/{HEAD}/status"
            ))
        );
    }
}

async fn reject_unknown_states() {
    for (state, aggregate) in [("unknown", "pending"), ("pending", "unknown")] {
        let origin = Origin::start(vec![
            Reply::json(&pull(12)),
            page(1, 1..=1),
            status_page(1, 41, "ci/41", state, aggregate),
        ])
        .await;
        let result = origin.session(true).completion_status(&target()).await;
        let cause = result.err().and_then(|error| match error.kind() {
            super::ErrorKind::DurableTaskDocument { source } => {
                Some((error.code(), source.category()))
            }
            _ => None,
        });
        assert_eq!(
            cause,
            Some((
                af_core::error_code::INTERNAL_DB_QUERY,
                serde_json::error::Category::Data
            ))
        );
    }
}

async fn reject_changing_contexts() {
    use DurableTaskRefusal::{InvalidTarget, StaleState};
    for (second, expected) in [
        (
            status_page(2, 42, "CI/41", "success", "success"),
            InvalidTarget,
        ),
        (
            status_page(2, 42, "ci/42", "success", "failure"),
            StaleState,
        ),
        (
            status_page(2, 42, "ci/42", "failure", "success"),
            StaleState,
        ),
        (contexts(2, 0, "success"), InvalidTarget),
        (contexts(2, 41, "success"), InvalidTarget),
        (contexts(3, 42, "success"), StaleState),
    ] {
        let origin = Origin::start(vec![
            Reply::json(&pull(12)),
            page(1, 1..=1),
            contexts(2, 41, "success"),
            second,
        ])
        .await;
        assert_eq!(
            refusal(origin.session(true).completion_status(&target()).await),
            Some(expected)
        );
    }
}

async fn verify_context_totals() {
    let empty = json!({"sha":HEAD,"total_count":0,"state":"pending","statuses":[]});
    for legacy in [
        json!({"sha":HEAD,"state":"success","statuses":[]}),
        json!({"sha":HEAD,"total_count":1,"state":"success","statuses":[]}),
        json!({"sha":HEAD,"total_count":0,"state":"success","statuses":[
            {"id":41,"context":"ci/41","state":"success"}
        ]}),
    ] {
        let origin = Origin::start(vec![
            Reply::json(&pull(12)),
            page(1, 1..=1),
            Reply::json(&legacy),
        ])
        .await;
        assert_eq!(
            refusal(origin.session(true).completion_status(&target()).await),
            Some(DurableTaskRefusal::StaleState)
        );
    }
    let origin = Origin::start(vec![
        Reply::json(&pull(12)),
        page(1, 1..=1),
        Reply::json(&empty),
        Reply::json(&pull(12)),
    ])
    .await;
    let snapshot = origin.session(true).completion_status(&target()).await.ok();
    assert_eq!(
        snapshot.map(|observed| observed.checks),
        Some(vec![super::check(
            1,
            "github-actions",
            "completed",
            Some("success")
        )])
    );
}
