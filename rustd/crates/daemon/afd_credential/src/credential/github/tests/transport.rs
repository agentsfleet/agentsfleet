//! The GitHub exchange against a loopback GitHub across `Full` and `ReadOnly`.
#![expect(
    clippy::expect_used,
    reason = "the loopback server and client are transport fixture preconditions"
)]

use af_core::test_util::trace::{Capture, CapturedEvent};
use serde_json::json;
use tracing::Level;

use super::super::GithubAccess;
use super::fake_github::{
    CREATED, FakeGithub, GONE, HOLDS_EVERYTHING, HOLDS_NO_CHECKS, IN_AN_HOUR, LATER, OK,
    mint_against_nothing,
};
use crate::credential::outcome::{Outcome, Retry};

#[tokio::test]
async fn a_configured_token_lifetime_sets_the_expiry() {
    let token = r#"{"token":"ghs_fixture","expires_at":"2026-01-01T00:00:00Z","permissions":{"contents":"write","actions":"read","checks":"read","metadata":"read"}}"#;
    let github = FakeGithub::answering((OK, HOLDS_EVERYTHING), (CREATED, token)).await;
    let lifetime = std::time::Duration::from_mins(20);
    let outcome = github.mint_for(GithubAccess::Full, lifetime).await;
    let minted = outcome.minted().expect("the response mints");
    assert_eq!(
        minted.expires_at,
        af_core::clock::after(super::fake_github::NOW, lifetime)
    );
}

#[tokio::test]
async fn full_and_read_only_mints_send_the_expected_request_bodies() {
    let full_token = r#"{"token":"ghs_full","expires_at":"2026-01-01T00:00:00Z","permissions":{"contents":"write","pull_requests":"write","workflows":"write","metadata":"read"}}"#;
    let full_gh = FakeGithub::answering((OK, HOLDS_EVERYTHING), (CREATED, full_token)).await;
    let full_outcome = full_gh.mint(GithubAccess::Full).await;
    let minted = full_outcome.minted().expect("full mode mints");
    assert_eq!(minted.token.as_str(), "ghs_full");
    assert_eq!(minted.expires_at, IN_AN_HOUR);
    assert!(minted.rotated_refresh_token.is_none());
    assert!(minted.edits_workflows, "GitHub granted it");
    assert_eq!(full_gh.asked_bodies(), vec![json!({})]);

    let ro_token = r#"{"token":"ghs_ro","permissions":{"contents":"read","actions":"read","pull_requests":"read","deployments":"read","metadata":"read"}}"#;
    let ro_gh = FakeGithub::answering((OK, HOLDS_NO_CHECKS), (CREATED, ro_token)).await;
    let ro_outcome = ro_gh.mint(GithubAccess::ReadOnly).await;
    let ro_minted = ro_outcome.minted().expect("read-only mode mints");
    assert!(
        !ro_minted.edits_workflows,
        "a reader holds no such permission"
    );
    assert_eq!(
        ro_gh.asked_bodies(),
        vec![json!({
            "permissions": {
                "actions": "read",
                "contents": "read",
                "deployments": "read",
                "metadata": "read",
                "pull_requests": "read",
            }
        })]
    );
}

#[tokio::test]
async fn a_read_only_mint_discards_any_writable_token() {
    let token = r#"{"token":"ghs_fixture","permissions":{"contents":"write"}}"#;
    let github = FakeGithub::answering((OK, HOLDS_EVERYTHING), (CREATED, token)).await;
    let capture = Capture::install();

    assert!(matches!(
        github.mint(GithubAccess::ReadOnly).await,
        Outcome::MintFailed(Retry::Permanent)
    ));
    let events = capture.events();
    let [warning]: [&CapturedEvent; 1] = events
        .iter()
        .filter(|event| event.field("event") == Some("github_mint_overreach"))
        .collect::<Vec<_>>()
        .try_into()
        .expect("exactly one overreach warning");
    assert_eq!(warning.level, Level::WARN);
    for name in ["overreach", "granted_count", "requested_count"] {
        assert!(warning.field(name).is_some(), "{name} in {warning:?}");
    }
    assert!(
        warning
            .fields
            .values()
            .all(|value| !value.contains("ghs_fixture")),
        "{warning:?}"
    );
}

#[tokio::test]
async fn an_installation_read_failure_keeps_its_retry_posture() {
    let never_asked = (CREATED, "{}");
    for (case, installation, expected) in [
        ("unauthorised", (401, GONE), Outcome::ReconnectRequired),
        ("uninstalled", (404, GONE), Outcome::ReconnectRequired),
        (
            "unavailable",
            (503, LATER),
            Outcome::MintFailed(Retry::Transient),
        ),
        (
            "unreadable",
            (OK, "not-json"),
            Outcome::MintFailed(Retry::Permanent),
        ),
    ] {
        let github = FakeGithub::answering(installation, never_asked).await;
        let outcome = github.mint(GithubAccess::Full).await;
        assert_eq!(
            std::mem::discriminant(&outcome),
            std::mem::discriminant(&expected),
            "{case}: {outcome:?}"
        );
        if let (Outcome::MintFailed(got), Outcome::MintFailed(want)) = (&outcome, &expected) {
            assert_eq!(got, want, "{case}");
        }
        assert!(github.asked_bodies().is_empty(), "{case}");
    }
}

#[tokio::test]
async fn token_request_failures_keep_their_retry_posture() {
    let refused = FakeGithub::answering((OK, HOLDS_EVERYTHING), (422, GONE)).await;
    assert!(matches!(
        refused.mint(GithubAccess::Full).await,
        Outcome::MintFailed(Retry::Permanent)
    ));

    for status in [401, 404] {
        let github = FakeGithub::answering((OK, HOLDS_EVERYTHING), (status, GONE)).await;
        assert!(matches!(
            github.mint(GithubAccess::Full).await,
            Outcome::ReconnectRequired
        ));
    }

    for status in [408, 429, 503] {
        let transient = FakeGithub::answering((OK, HOLDS_EVERYTHING), (status, LATER)).await;
        assert!(
            matches!(
                transient.mint(GithubAccess::Full).await,
                Outcome::MintFailed(Retry::Transient)
            ),
            "{status} must classify as transient"
        );
    }

    let malformed = FakeGithub::answering((OK, HOLDS_EVERYTHING), (CREATED, "not-json")).await;
    assert!(matches!(
        malformed.mint(GithubAccess::Full).await,
        Outcome::MintFailed(Retry::Permanent)
    ));

    let empty_token = FakeGithub::answering(
        (OK, HOLDS_EVERYTHING),
        (
            CREATED,
            r#"{"token":"","permissions":{"contents":"read","metadata":"read"}}"#,
        ),
    )
    .await;
    assert!(matches!(
        empty_token.mint(GithubAccess::Full).await,
        Outcome::MintFailed(Retry::Permanent)
    ));
}

#[tokio::test]
async fn a_github_that_never_answers_is_retried_not_given_up_on() {
    assert!(matches!(
        mint_against_nothing().await,
        Outcome::MintFailed(Retry::Transient)
    ));
}
