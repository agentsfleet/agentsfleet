//! A checkpoint conflict over a repository base names the base's state.

#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use afd_fleet::durable_task::DurableTaskRefusal;
use axum::response::IntoResponse;
use http::StatusCode;
use serde_json::{Value, json};

/// The status and problem body the checkpoint routes answer `reason` with.
async fn rendered(reason: DurableTaskRefusal) -> (StatusCode, Value) {
    let response = super::refusal(afd_fleet::Error::from(reason)).into_response();
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("a problem body");
    let problem = serde_json::from_slice(&body).expect("a JSON problem");
    (status, problem)
}

// Value: protects=the plan route's 409 for a base another task is saving and
// the commit route's 409 for a base retired unsaved both carry the base's
// state, so a client recovers without another read; fails_when=either
// conflict renders with no `current_state`, or a refusal that is no conflict
// gains one; seam=the function both routes map their store failure through.
#[tokio::test]
async fn a_base_conflict_names_its_state() {
    for (reason, code, state) in [
        (DurableTaskRefusal::BasePending, "UZ-DT-011", "saving"),
        (DurableTaskRefusal::BaseRetired, "UZ-DT-002", "retired"),
    ] {
        let (status, problem) = rendered(reason).await;
        assert_eq!(status, StatusCode::CONFLICT, "{problem}");
        assert_eq!(problem.get("error_code"), Some(&json!(code)), "{problem}");
        assert_eq!(
            problem.get("current_state"),
            Some(&json!(state)),
            "{problem}"
        );
    }
    let (status, problem) = rendered(DurableTaskRefusal::NotFound).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{problem}");
    assert_eq!(problem.get("current_state"), None, "{problem}");
}
