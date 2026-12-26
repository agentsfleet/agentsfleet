//! Wire-decoder, pagination, error-classification, and transport-cap tests for `ClerkApiKeys`.
#![expect(
    clippy::expect_used,
    reason = "test module: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;
use std::time::Duration;

use af_core::test_util::trace::Capture;
use afd_auth::api_key::{ApiKeyVerifier as _, ApiKeyVerifyError};
use afd_auth::credential::Presented;
use afd_auth::principal::Subject;
use serde_json::json;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use super::fake_clerk::{FakeClerkState, spawn_fake_clerk};
use super::secret;
use crate::api_keys::wire::{
    ClerkApiKeyDto, classify_verify_failure, decode_created, decode_verified, is_duplicate_error,
    to_summary,
};
use crate::api_keys::{ApiKeyStoreError, ClerkApiKeys};
use crate::provider::USER_MAX_RESPONSE_BYTES;
use crate::transport::Transport;

fn push_scripted(state: &FakeClerkState, status: u16, body: &str) {
    state
        .scripted_responses
        .lock()
        .expect("lock")
        .push_back((status, body.to_owned()));
}

async fn spawn_raw_responder(response: Vec<u8>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handle = tokio::spawn(async move {
        if let Ok((mut stream, _)) = listener.accept().await {
            let mut request = Vec::new();
            let mut byte = [0_u8; 1];
            while stream.read_exact(&mut byte).await.is_ok() {
                request.push(byte[0]);
                if request.ends_with(b"\r\n\r\n") {
                    break;
                }
            }
            drop(stream.write_all(&response).await);
            drop(stream.shutdown().await);
        }
    });
    (format!("http://{addr}/v1"), handle)
}

fn sample_dto(created_at: i64, revoked: bool, updated_at: Option<i64>) -> ClerkApiKeyDto {
    ClerkApiKeyDto {
        id: "ak_1".to_owned(),
        name: "k".to_owned(),
        subject: "user_1".to_owned(),
        secret: None,
        revoked,
        expired: false,
        created_at,
        updated_at,
    }
}

#[test]
fn wire_decoders_reject_malformed_payloads_and_bad_timestamps() {
    assert_eq!(
        decode_verified(b"not-json").expect_err("bad verify json"),
        ApiKeyVerifyError::Unavailable
    );
    assert_eq!(
        decode_verified(br#"{"id":"ak_1","name":"k","subject":"","created_at":1700000000000}"#)
            .expect_err("blank subject"),
        ApiKeyVerifyError::Unavailable
    );
    assert_eq!(
        classify_verify_failure(400, br#"{"errors":[{"code":"other_reason"}]}"#),
        ApiKeyVerifyError::Invalid
    );
    assert_eq!(
        decode_created(b"not-json").expect_err("bad create json"),
        ApiKeyStoreError::Unavailable
    );
    assert_eq!(
        decode_created(br#"{"id":"ak_1","name":"k","subject":"u","created_at":1700000000000}"#)
            .expect_err("missing secret"),
        ApiKeyStoreError::Unavailable
    );
    let bad_ts =
        br#"{"id":"ak_1","name":"k","subject":"u","secret":"ak_s","created_at":999999999999999999}"#;
    assert_eq!(
        decode_created(bad_ts).expect_err("out-of-range created_at"),
        ApiKeyStoreError::Unavailable
    );
}

#[test]
fn wire_summary_and_duplicate_classifiers_handle_revoked_and_error_variants() {
    assert_eq!(
        to_summary(sample_dto(i64::MAX, false, None)).expect_err("bad created_at"),
        ApiKeyStoreError::Unavailable
    );
    let revoked = to_summary(sample_dto(1_700_000_000_000, true, Some(1_700_000_060_000)))
        .expect("revoked summary");
    assert_eq!(
        revoked.revoked_at.map(jiff::Timestamp::as_millisecond),
        Some(1_700_000_060_000)
    );
    assert_eq!(
        to_summary(sample_dto(1_700_000_000_000, true, Some(i64::MAX)))
            .expect_err("bad updated_at"),
        ApiKeyStoreError::Unavailable
    );
    assert!(is_duplicate_error(409, b"{}"));
    assert!(is_duplicate_error(
        400,
        br#"{"errors":[{"code":"already_exists"}]}"#
    ));
    assert!(is_duplicate_error(
        422,
        br#"{"errors":[{"code":"duplicate_name"}]}"#
    ));
    assert!(!is_duplicate_error(
        400,
        br#"{"errors":[{"code":"unrelated"}]}"#
    ));
    assert!(!is_duplicate_error(
        400,
        br#"{"errors":[{"code":"subject_not_exists"}]}"#
    ));
    assert_eq!(
        classify_verify_failure(
            400,
            br#"{"errors":[{"code":"authentication_token_expired"}]}"#
        ),
        ApiKeyVerifyError::Invalid
    );
    assert!(!is_duplicate_error(400, b"bad-json"));
    assert!(!is_duplicate_error(500, b"{}"));
}

#[tokio::test]
async fn manage_list_pagination_and_create_error_paths() {
    let state = Arc::new(FakeClerkState::default());
    let (base, task) = spawn_fake_clerk(Arc::clone(&state)).await;
    let client = ClerkApiKeys::new(&base, secret(), Duration::from_secs(5), &Transport::Direct)
        .expect("client");
    let subject = Subject::new("user_page_1").expect("subject");

    push_scripted(&state, 500, r#"{"errors":[]}"#);
    assert_eq!(
        client.list(&subject).await.expect_err("list 500"),
        ApiKeyStoreError::Unavailable
    );
    push_scripted(&state, 200, "not-json");
    assert_eq!(
        client.list(&subject).await.expect_err("list bad json"),
        ApiKeyStoreError::Unavailable
    );
    {
        let mut keys = state.keys.lock().expect("lock");
        // Past twenty pages, each page past 256 KiB.
        let name = "k".repeat(3 * 1024);
        for idx in 0..2_101usize {
            let id = format!("ak_pg_{idx:04}");
            keys.insert(
                id.clone(),
                json!({"id": id, "name": format!("{name}-{idx}"), "subject": subject.as_str(),
                       "revoked": false, "expired": false, "created_at": 1_700_000_000_000i64}),
            );
        }
    }
    assert_eq!(
        client.list(&subject).await.expect("every page").len(),
        2_101
    );

    let fresh = Subject::new("user_create_err").expect("fresh");
    for (status, expected) in [
        (409, ApiKeyStoreError::DuplicateName),
        (500, ApiKeyStoreError::Unavailable),
    ] {
        push_scripted(&state, 200, r#"{"data":[],"total_count":0}"#);
        push_scripted(&state, status, r#"{"errors":[]}"#);
        assert_eq!(
            client.create(&fresh, "k").await.expect_err("create err"),
            expected
        );
    }
    task.abort();
}

#[tokio::test]
async fn manage_fetch_and_revoke_error_paths() {
    let state = Arc::new(FakeClerkState::default());
    let (base, task) = spawn_fake_clerk(Arc::clone(&state)).await;
    let client = ClerkApiKeys::new(&base, secret(), Duration::from_secs(5), &Transport::Direct)
        .expect("client");
    let subject = Subject::new("user_err_ops").expect("subject");
    let active = client.create(&subject, "active-k").await.expect("create");
    let active_json = state
        .keys
        .lock()
        .expect("lock")
        .get(active.id.as_ref())
        .expect("seeded")
        .to_string();

    for (status, body, expected) in [
        (404, "{}", ApiKeyStoreError::NotFound),
        (500, "{}", ApiKeyStoreError::Unavailable),
        (200, "not-json", ApiKeyStoreError::Unavailable),
    ] {
        push_scripted(&state, status, body);
        assert_eq!(
            client
                .revoke(&subject, &active.id)
                .await
                .expect_err("fetch"),
            expected
        );
        push_scripted(&state, 200, &active_json);
        push_scripted(&state, status, body);
        assert_eq!(
            client
                .revoke(&subject, &active.id)
                .await
                .expect_err("revoke"),
            expected
        );
    }
    task.abort();
}

#[tokio::test]
async fn manage_delete_error_paths() {
    let state = Arc::new(FakeClerkState::default());
    let (base, task) = spawn_fake_clerk(Arc::clone(&state)).await;
    let client = ClerkApiKeys::new(&base, secret(), Duration::from_secs(5), &Transport::Direct)
        .expect("client");
    let subject = Subject::new("user_del_ops").expect("subject");
    let key = client.create(&subject, "del-k").await.expect("create");
    let _ = client.revoke(&subject, &key.id).await.expect("revoke");
    let revoked_json = state
        .keys
        .lock()
        .expect("lock")
        .get(key.id.as_ref())
        .expect("revoked")
        .to_string();
    for (status, expected) in [
        (404, ApiKeyStoreError::NotFound),
        (500, ApiKeyStoreError::Unavailable),
    ] {
        push_scripted(&state, 200, &revoked_json);
        push_scripted(&state, status, "{}");
        assert_eq!(
            client
                .delete(&subject, &key.id)
                .await
                .expect_err("delete err"),
            expected
        );
    }
    task.abort();
}

#[tokio::test]
async fn client_debug_redacts_secret_and_reports_unreachable_port() {
    let provider_secret = secret();
    let client = ClerkApiKeys::new(
        "http://127.0.0.1:1/v1",
        provider_secret.clone(),
        Duration::from_secs(2),
        &Transport::Direct,
    )
    .expect("client");
    let debug_str = format!("{client:?}");
    assert!(debug_str.contains("ClerkApiKeys") && debug_str.contains("endpoint"));
    assert!(!debug_str.contains(provider_secret.expose()));
    assert!(!debug_str.contains("secret"));
    let presented = Presented::new("ak_closed_port").expect("presented");
    assert_eq!(
        client
            .verify_api_key(&presented)
            .await
            .expect_err("unreachable port transport error"),
        ApiKeyVerifyError::Unavailable
    );
}

#[tokio::test]
async fn client_send_handles_oversized_and_truncated_bodies() {
    let capture = Capture::install();
    let subject = Subject::new("user_cap").expect("subject");
    let mut big_resp = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        USER_MAX_RESPONSE_BYTES + 1
    )
    .into_bytes();
    big_resp.extend(std::iter::repeat_n(b'a', USER_MAX_RESPONSE_BYTES + 1));
    let (big_base, big_task) = spawn_raw_responder(big_resp).await;
    let big_client = ClerkApiKeys::new(
        &big_base,
        secret(),
        Duration::from_secs(2),
        &Transport::Direct,
    )
    .expect("big client");
    assert_eq!(
        big_client.list(&subject).await.expect_err("oversized body"),
        ApiKeyStoreError::Unavailable
    );
    big_task.abort();

    let trunc = b"HTTP/1.1 200 OK\r\nContent-Length: 4096\r\n\r\npartial".to_vec();
    let (trunc_base, trunc_task) = spawn_raw_responder(trunc).await;
    let trunc_client = ClerkApiKeys::new(
        &trunc_base,
        secret(),
        Duration::from_secs(2),
        &Transport::Direct,
    )
    .expect("trunc client");
    assert_eq!(
        trunc_client
            .list(&subject)
            .await
            .expect_err("truncated body"),
        ApiKeyStoreError::Unavailable
    );
    trunc_task.abort();

    let events = capture.events();
    let reasons: Vec<_> = events
        .iter()
        .filter(|ev| ev.field("event") == Some("clerk_api_keys_body_read_failed"))
        .map(|ev| ev.field("reason"))
        .collect();
    assert_eq!(reasons, vec![Some("too_large"), Some("transport")]);
}
