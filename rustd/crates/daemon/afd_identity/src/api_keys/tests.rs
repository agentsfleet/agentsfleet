//! Unit and loopback HTTP tests for `ClerkApiKeys` verification, caching, and CRUD.
#![expect(
    clippy::expect_used,
    reason = "test module: an unmet precondition should fail the test loudly"
)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use afd_auth::api_key::{ApiKeyVerifier as _, ApiKeyVerifyError};
use afd_auth::credential::Presented;
use afd_auth::principal::Subject;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;

use super::{ApiKeyStoreError, ClerkApiKeys};
use crate::provider::ProviderSecret;
use crate::transport::Transport;

#[derive(Default)]
struct FakeClerkState {
    verify_hits: AtomicUsize,
    keys: Mutex<HashMap<String, Value>>,
    next_id: AtomicUsize,
    force_verify_response: Mutex<Option<(u16, String)>>,
    force_status: Mutex<Option<u16>>,
    verify_gate: Mutex<
        Option<(
            tokio::sync::oneshot::Sender<()>,
            tokio::sync::oneshot::Receiver<()>,
        )>,
    >,
}

async fn spawn_fake_clerk(state: Arc<FakeClerkState>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handle = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let st = Arc::clone(&state);
            tokio::spawn(async move {
                let mut buf = vec![0u8; 16384];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(buf.get(..n).unwrap_or_default());
                let (method, path, body) = parse_http(&req);
                if method == "POST" && path == "/v1/api_keys/verify" {
                    let gate = st.verify_gate.lock().expect("lock").take();
                    if let Some((entered, release)) = gate {
                        let _entered = entered.send(());
                        let _released = release.await;
                    }
                }
                let (status, json_body) = handle_clerk(&st, method, path, body);
                let resp = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{json_body}",
                    json_body.len()
                );
                let _write_res = stream.write_all(resp.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}/v1"), handle)
}

fn parse_http(req: &str) -> (&str, &str, &str) {
    let (head, body) = req.split_once("\r\n\r\n").unwrap_or((req, ""));
    let mut parts = head.lines().next().unwrap_or("").split_whitespace();
    (parts.next().unwrap_or(""), parts.next().unwrap_or(""), body)
}

fn handle_verify(state: &FakeClerkState, body: &str) -> (u16, String) {
    state.verify_hits.fetch_add(1, Ordering::SeqCst);
    let forced = state.force_verify_response.lock().expect("lock").clone();
    if let Some(resp) = forced {
        return resp;
    }
    let parsed: Value = serde_json::from_str(body).unwrap_or_default();
    let secret = parsed.get("secret").and_then(Value::as_str).unwrap_or("");
    let keys = state.keys.lock().expect("lock");
    keys.values()
        .find(|v| v.get("secret").and_then(Value::as_str) == Some(secret))
        .map_or_else(
            || {
                (
                    404,
                    r#"{"errors":[{"code":"resource_not_found"}]}"#.to_owned(),
                )
            },
            |found| (200, found.to_string()),
        )
}

fn handle_item(state: &FakeClerkState, method: &str, rest: &str) -> (u16, String) {
    if let Some(id) = rest.strip_suffix("/revoke")
        && method == "POST"
    {
        let mut keys = state.keys.lock().expect("lock");
        if let Some(rec) = keys.get_mut(id) {
            if let Some(obj) = rec.as_object_mut() {
                obj.insert("revoked".to_owned(), json!(true));
                obj.insert("updated_at".to_owned(), json!(1_700_000_060_000i64));
            }
            return (200, rec.to_string());
        }
        return (404, "{}".to_owned());
    }
    let mut keys = state.keys.lock().expect("lock");
    match method {
        "GET" => keys
            .get(rest)
            .map_or_else(|| (404, "{}".to_owned()), |v| (200, v.to_string())),
        "DELETE" => keys.remove(rest).map_or_else(
            || (404, "{}".to_owned()),
            |_| (200, json!({"deleted": true}).to_string()),
        ),
        _ => (404, "{}".to_owned()),
    }
}

fn handle_clerk(state: &FakeClerkState, method: &str, path: &str, body: &str) -> (u16, String) {
    let forced_status = *state.force_status.lock().expect("lock");
    if let Some(code) = forced_status {
        return (code, r#"{"errors":[{"code":"server_error"}]}"#.to_owned());
    }
    if method == "POST" && path == "/v1/api_keys/verify" {
        return handle_verify(state, body);
    }
    if method == "GET" && path.starts_with("/v1/api_keys?") {
        let subject = path
            .split("subject=")
            .nth(1)
            .and_then(|s| s.split('&').next())
            .unwrap_or("");
        let keys = state.keys.lock().expect("lock");
        let list: Vec<Value> = keys
            .values()
            .filter(|v| v.get("subject").and_then(Value::as_str) == Some(subject))
            .cloned()
            .collect();
        let total = list.len();
        return (
            200,
            json!({ "data": list, "total_count": total }).to_string(),
        );
    }
    if method == "POST" && path == "/v1/api_keys" {
        let parsed: Value = serde_json::from_str(body).unwrap_or_default();
        let seq = state.next_id.fetch_add(1, Ordering::SeqCst) + 1;
        let id = format!("ak_id_{seq}");
        let rec = json!({
            "id": id,
            "name": parsed.get("name").cloned().unwrap_or(Value::Null),
            "subject": parsed.get("subject").cloned().unwrap_or(Value::Null),
            "secret": format!("ak_secret_{seq}_abcdef"),
            "revoked": false,
            "expired": false,
            "created_at": 1_700_000_000_000i64,
            "updated_at": 1_700_000_000_000i64,
        });
        state.keys.lock().expect("lock").insert(id, rec.clone());
        return (201, rec.to_string());
    }
    if let Some(rest) = path.strip_prefix("/v1/api_keys/") {
        return handle_item(state, method, rest);
    }
    (404, "{}".to_owned())
}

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

    for (status, body, expected) in [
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
    ] {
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

    let _bad_url = ClerkApiKeys::new(
        "not-a-url",
        secret(),
        Duration::from_secs(1),
        &Transport::Direct,
    )
    .expect_err("invalid URL must fail");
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
