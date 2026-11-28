//! Runner credential maintenance against live Postgres.
#![cfg(feature = "test-util")]
#![expect(clippy::expect_used, reason = "test preconditions fail loudly")]

use crate::requests;
use crate::support;
use af_core::id::Uuid7;
use af_wire::runner::{NetworkPolicy, SandboxTier};
use afd_api_wire::admin::RunnerAdminAction;
use afd_auth::credential::{CredentialKind, Presented};
use afd_auth::directory::{CredentialDirectory as _, Digest};
use afd_state::Credentials;

use self::requests::enrolment;
use self::support::Fixtures;
use crate::rows::Row;

const ACTOR: &str = "fixture:platform-operator";

#[tokio::test]
#[ignore = "needs live Postgres and NATS: make test-integration-rustd"]
async fn test_runner_selftest_request_distinguishes_missing_and_revoked() {
    let fixtures = Fixtures::create().await;
    let enrolled = fixtures
        .runners()
        .register(
            &enrolment(SandboxTier::Firecracker, NetworkPolicy::AllowAll, 1),
            "fixture:platform-operator",
            fixtures.enrolled_at(),
        )
        .await
        .expect("the runner enrols");

    let (requested, asked) = fixtures
        .clock_around(
            fixtures
                .runners()
                .platform()
                .request_selftest(&enrolled.runner_id),
        )
        .await;
    let requested = requested.expect("a live runner records the ask");
    assert!(
        asked.contains(&requested.requested_at()),
        "the ask is stamped on the database clock"
    );
    assert_eq!(
        fixtures
            .instant(Row::Runner(&enrolled.runner_id), "selftest_requested_at")
            .await,
        Some(requested.requested_at()),
        "the answer reports the instant the row stores"
    );

    fixtures
        .runners()
        .platform()
        .transition(
            &enrolled.runner_id,
            RunnerAdminAction::Revoke,
            ACTOR,
            af_core::clock::after(fixtures.enrolled_at(), std::time::Duration::from_millis(2)),
        )
        .await
        .expect("the runner is revoked");
    let revoked = fixtures
        .runners()
        .platform()
        .request_selftest(&enrolled.runner_id)
        .await
        .expect_err("a revoked runner cannot collect an ask");
    assert_eq!(revoked.code().as_str(), "UZ-RUN-018");

    let missing = Uuid7::parse("019329c5-0000-7000-8000-0000000000ff")
        .expect("the missing fixture is a UUIDv7");
    let absent = fixtures
        .runners()
        .platform()
        .request_selftest(&missing)
        .await
        .expect_err("a missing runner stays distinct from revocation");
    assert_eq!(absent.code().as_str(), "UZ-RUN-014");

    fixtures.cleanup().await;
}

#[tokio::test]
#[ignore = "needs live Postgres and NATS: make test-integration-rustd"]
async fn test_runner_rotation_takeover() {
    let fixtures = Fixtures::create().await;
    let enrolled = fixtures
        .runners()
        .register(
            &enrolment(SandboxTier::Firecracker, NetworkPolicy::AllowAll, 1),
            "fixture:platform-operator",
            fixtures.enrolled_at(),
        )
        .await
        .expect("the runner enrols");
    let old_digest = Digest::of_minted(enrolled.token.expose());
    let directory = Credentials::new(fixtures.database.clone());
    assert!(
        directory
            .resolve(CredentialKind::RunnerToken, &old_digest)
            .await
            .expect("the directory answers")
            .is_some()
    );

    let rotated = fixtures
        .runners()
        .platform()
        .rotate_token(
            &enrolled.runner_id,
            ACTOR,
            af_core::clock::after(fixtures.enrolled_at(), std::time::Duration::from_millis(1)),
        )
        .await
        .expect("a live runner credential rotates");
    let presented = Presented::from_authorization(&format!("Bearer {}", rotated.expose()))
        .expect("the minted token is presentable");
    let new_digest = Digest::of(&presented);

    assert!(
        directory
            .resolve(CredentialKind::RunnerToken, &old_digest)
            .await
            .expect("the old lookup answers")
            .is_none(),
        "the old credential stops authenticating immediately"
    );
    assert!(
        directory
            .resolve(CredentialKind::RunnerToken, &new_digest)
            .await
            .expect("the new lookup answers")
            .is_some(),
        "the replacement credential authenticates"
    );
    assert_eq!(
        fixtures.events(&enrolled.runner_id).await,
        vec![
            "runner_registered".to_owned(),
            "runner_token_rotated".to_owned()
        ]
    );

    fixtures.cleanup().await;
}
