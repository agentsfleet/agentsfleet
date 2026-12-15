//! Unit and loopback HTTP tests for `ClerkApiKeys` verification, caching, and CRUD.
#![expect(
    clippy::expect_used,
    reason = "test module: an unmet precondition should fail the test loudly"
)]

mod fake_clerk;
mod wire_and_errors;

use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use afd_auth::api_key::{ApiKeyVerifier as _, ApiKeyVerifyError};
use afd_auth::credential::Presented;
use afd_auth::principal::Subject;

use self::fake_clerk::{FakeClerkState, spawn_fake_clerk};
use super::{ApiKeyStoreError, ClerkApiKeys};
use crate::provider::ProviderSecret;
use crate::transport::Transport;

const VERIFY_FAILURE_CASES: [(u16, &str, ApiKeyVerifyError); 7] = [
    (
        400,
        r#"{"errors":[{"code":"api_key_revoked"}]}"#,
        ApiKeyVerifyError::Revoked,
    ),
    (
        400,
        r#"{"errors":[{"code":"api_key_expired"}]}"#,
        ApiKeyVerifyError::Expired,
    ),
    (
        404,
        r#"{"errors":[{"code":"not_found"}]}"#,
        ApiKeyVerifyError::Invalid,
    ),
    (
        401,
        r#"{"errors":[{"code":"authentication_invalid"}]}"#,
        ApiKeyVerifyError::Unavailable,
    ),
    (
        400,
        r#"{"errors":[{"code":"authorization_invalid"}]}"#,
        ApiKeyVerifyError::Unavailable,
    ),
    (
        500,
        r#"{"errors":[{"code":"internal"}]}"#,
        ApiKeyVerifyError::Unavailable,
    ),
    (
        200,
        r#"{"id":"ak_1","name":"k","subject":"user_1","revoked":false,"expired":true,"created_at":1700000000000}"#,
        ApiKeyVerifyError::Expired,
    ),
];

fn secret() -> ProviderSecret {
    ProviderSecret::new("sk_test_clerk_fixture").expect("secret")
}

#[tokio::test]
async fn verify_caches_live_keys_and_evicts_on_subject_deletion() {
    let state = Arc::new(FakeClerkState::default());
    let (base, task) = spawn_fake_clerk(Arc::clone(&state)).await;
    let client = ClerkApiKeys::new(&base, secret(), Duration::from_secs(5), &Transport::Direct)
        .expect("clerk client");
    let subject = Subject::new("user_owner_1").expect("subject");

    let created = client.create(&subject, "ci-key").await.expect("create");
    assert!(format!("{created:?}").contains("<redacted>"));
    assert!(!format!("{created:?}").contains(created.secret.expose()));
    assert_eq!(
        client
            .create(&subject, "ci-key")
            .await
            .expect_err("duplicate key name fails"),
        ApiKeyStoreError::DuplicateName
    );

    let presented = Presented::new(created.secret.expose()).expect("presented");
    let first = client.verify_api_key(&presented).await.expect("verify 1");
    let second = client.verify_api_key(&presented).await.expect("verify 2");
    assert_eq!(first, second);
    assert_eq!(state.verify_hits.load(Ordering::SeqCst), 1);

    client.evict_subject(&subject);
    let _ = client.verify_api_key(&presented).await.expect("verify 3");
    assert_eq!(state.verify_hits.load(Ordering::SeqCst), 2);
    task.abort();
}

#[tokio::test]
async fn revoke_and_delete_enforce_ownership_and_evict_cache() {
    let state = Arc::new(FakeClerkState::default());
    let (base, task) = spawn_fake_clerk(Arc::clone(&state)).await;
    let client = ClerkApiKeys::new(&base, secret(), Duration::from_secs(5), &Transport::Direct)
        .expect("clerk client");
    let subject = Subject::new("user_owner_2").expect("subject");
    let other = Subject::new("user_other").expect("other");

    let created = client.create(&subject, "deploy").await.expect("create");
    let presented = Presented::new(created.secret.expose()).expect("presented");
    let _ = client
        .verify_api_key(&presented)
        .await
        .expect("prime cache");

    assert_eq!(
        client
            .delete(&subject, &created.id)
            .await
            .expect_err("active key cannot delete"),
        ApiKeyStoreError::StillActive
    );
    assert_eq!(
        client
            .revoke(&other, &created.id)
            .await
            .expect_err("other subject cannot revoke"),
        ApiKeyStoreError::NotFound
    );

    let revoked_at = client.revoke(&subject, &created.id).await.expect("revoke");
    assert_eq!(revoked_at.as_millisecond(), 1_700_000_060_000);
    assert_eq!(
        client
            .revoke(&subject, &created.id)
            .await
            .expect_err("second revoke fails"),
        ApiKeyStoreError::AlreadyRevoked
    );
    assert_eq!(
        client
            .verify_api_key(&presented)
            .await
            .expect_err("revoked key fails"),
        ApiKeyVerifyError::Revoked
    );

    client.delete(&subject, &created.id).await.expect("delete");
    assert_eq!(client.list(&subject).await.expect("list").len(), 0);
    task.abort();
}

#[tokio::test]
async fn verify_classifies_expired_revoked_invalid_and_unavailable() {
    let state = Arc::new(FakeClerkState::default());
    let (base, task) = spawn_fake_clerk(Arc::clone(&state)).await;
    let client = ClerkApiKeys::new(&base, secret(), Duration::from_secs(5), &Transport::Direct)
        .expect("clerk client");
    let presented = Presented::new("ak_probe_123").expect("presented");

    for (status, body, expected) in VERIFY_FAILURE_CASES {
        *state.force_verify_response.lock().expect("lock") = Some((status, body.to_owned()));
        assert_eq!(
            client
                .verify_api_key(&presented)
                .await
                .expect_err("non-live key fails"),
            expected,
            "status={status} body={body}"
        );
    }

    assert_eq!(
        ClerkApiKeys::new(
            "not-a-url",
            secret(),
            Duration::from_secs(1),
            &Transport::Direct,
        )
        .expect_err("invalid URL must fail"),
        ApiKeyStoreError::Unavailable
    );
    task.abort();
}

#[tokio::test]
async fn verify_skips_cache_insert_when_evicted_mid_flight() {
    let state = Arc::new(FakeClerkState::default());
    let (base, task) = spawn_fake_clerk(Arc::clone(&state)).await;
    let client = ClerkApiKeys::new(&base, secret(), Duration::from_secs(5), &Transport::Direct)
        .expect("clerk client");
    let subject = Subject::new("user_race_1").expect("subject");
    let created = client.create(&subject, "race").await.expect("create");
    let presented = Presented::new(created.secret.expose()).expect("presented");

    let (entered_tx, entered_rx) = tokio::sync::oneshot::channel();
    let (release_tx, release_rx) = tokio::sync::oneshot::channel();
    *state.verify_gate.lock().expect("lock") = Some((entered_tx, release_rx));

    let client_bg = client.clone();
    let presented_bg = presented.clone();
    let inflight = tokio::spawn(async move { client_bg.verify_api_key(&presented_bg).await });
    entered_rx.await.expect("verify entered");
    client.evict_key(&created.id);
    release_tx.send(()).expect("release verify");
    let _ = inflight.await.expect("join").expect("first verify");

    let _ = client
        .verify_api_key(&presented)
        .await
        .expect("second verify");
    assert_eq!(state.verify_hits.load(Ordering::SeqCst), 2);
    task.abort();
}

fn live_verify_reply(id: &str, name: &str, subject: &str) -> String {
    serde_json::json!({
        "id": id,
        "name": name,
        "subject": subject,
        "revoked": false,
        "expired": false,
        "created_at": 1_700_000_000_000_i64,
    })
    .to_string()
}

#[tokio::test]
async fn verify_rejects_revoked_and_deleted_keys_when_verify_edge_is_stale() {
    let state = Arc::new(FakeClerkState::default());
    let (base, task) = spawn_fake_clerk(Arc::clone(&state)).await;
    let client = ClerkApiKeys::new(&base, secret(), Duration::from_secs(5), &Transport::Direct)
        .expect("clerk client");
    let subject = Subject::new("user_stale_edge").expect("subject");
    let created = client.create(&subject, "edge-lag").await.expect("create");
    let presented = Presented::new(created.secret.expose()).expect("presented");
    let stale_reply = live_verify_reply(&created.id, &created.name, subject.as_str());

    let _ = client.verify_api_key(&presented).await.expect("prime");
    *state.force_verify_response.lock().expect("lock") = Some((200, stale_reply));
    let _ = client.revoke(&subject, &created.id).await.expect("revoke");
    assert_eq!(
        client
            .verify_api_key(&presented)
            .await
            .expect_err("revoked"),
        ApiKeyVerifyError::Revoked
    );

    client.delete(&subject, &created.id).await.expect("delete");
    assert_eq!(
        client
            .verify_api_key(&presented)
            .await
            .expect_err("deleted"),
        ApiKeyVerifyError::Invalid
    );
    task.abort();
}

#[tokio::test]
async fn verify_fails_closed_when_live_confirmation_errors_or_mismatches() {
    let state = Arc::new(FakeClerkState::default());
    let (base, task) = spawn_fake_clerk(Arc::clone(&state)).await;
    let client = ClerkApiKeys::new(&base, secret(), Duration::from_secs(5), &Transport::Direct)
        .expect("clerk client");
    let subject = Subject::new("user_confirm_fail").expect("subject");
    let created = client.create(&subject, "edge-fail").await.expect("create");
    let presented = Presented::new(created.secret.expose()).expect("presented");
    let stale_reply = live_verify_reply(&created.id, &created.name, subject.as_str());

    let expired_reply = format!(
        r#"{{"id":"{}","name":"{}","subject":"{}","revoked":false,"expired":true,"created_at":1700000000000}}"#,
        created.id, created.name, subject
    );
    state.scripted_responses.lock().expect("lock").extend([
        (200, stale_reply.clone()),
        (503, r#"{"errors":[]}"#.to_owned()),
        (200, stale_reply.clone()),
        (
            200,
            live_verify_reply(&created.id, &created.name, "user_other"),
        ),
        (200, stale_reply.clone()),
        (
            200,
            live_verify_reply("ak_other", &created.name, subject.as_str()),
        ),
        (200, stale_reply),
        (200, expired_reply),
    ]);
    assert_eq!(
        client
            .verify_api_key(&presented)
            .await
            .expect_err("503 fails closed"),
        ApiKeyVerifyError::Unavailable
    );
    assert_eq!(
        client
            .verify_api_key(&presented)
            .await
            .expect_err("subject mismatch fails closed"),
        ApiKeyVerifyError::Invalid
    );
    assert_eq!(
        client
            .verify_api_key(&presented)
            .await
            .expect_err("id mismatch fails closed"),
        ApiKeyVerifyError::Invalid
    );
    assert_eq!(
        client
            .verify_api_key(&presented)
            .await
            .expect_err("expired live lookup fails closed"),
        ApiKeyVerifyError::Expired
    );

    *state.force_verify_response.lock().expect("lock") =
        Some((200, live_verify_reply("..", "bad", subject.as_str())));
    assert_eq!(
        client
            .verify_api_key(&presented)
            .await
            .expect_err("relative id fails closed"),
        ApiKeyVerifyError::Invalid
    );
    task.abort();
}
