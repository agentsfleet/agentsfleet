//! Loopback fake Clerk Backend API server for `api_keys` unit tests.
#![expect(
    clippy::expect_used,
    reason = "test module: an unmet precondition should fail the test loudly"
)]

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

type VerifyGate = (oneshot::Sender<()>, oneshot::Receiver<()>);

#[derive(Default)]
pub(super) struct FakeClerkState {
    pub(super) verify_hits: AtomicUsize,
    pub(super) keys: Mutex<HashMap<String, Value>>,
    pub(super) next_id: AtomicUsize,
    pub(super) force_verify_response: Mutex<Option<(u16, String)>>,
    pub(super) scripted_responses: Mutex<VecDeque<(u16, String)>>,
    pub(super) verify_gate: Mutex<Option<VerifyGate>>,
}

pub(super) async fn spawn_fake_clerk(
    state: Arc<FakeClerkState>,
) -> (String, tokio::task::JoinHandle<()>) {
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

fn query_usize(path: &str, key: &str, default: usize) -> usize {
    let needle = format!("{key}=");
    path.split(&needle)
        .nth(1)
        .and_then(|s| s.split('&').next())
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

fn handle_list(state: &FakeClerkState, path: &str) -> (u16, String) {
    let subject = path
        .split("subject=")
        .nth(1)
        .and_then(|s| s.split('&').next())
        .unwrap_or("");
    let offset = query_usize(path, "offset", 0);
    let limit = query_usize(path, "limit", 100);
    let keys = state.keys.lock().expect("lock");
    let mut list: Vec<Value> = keys
        .values()
        .filter(|v| v.get("subject").and_then(Value::as_str) == Some(subject))
        .cloned()
        .collect();
    list.sort_by(|a, b| {
        a.get("id")
            .and_then(Value::as_str)
            .cmp(&b.get("id").and_then(Value::as_str))
    });
    let total = list.len();
    let page: Vec<Value> = list.into_iter().skip(offset).take(limit).collect();
    (
        200,
        json!({ "data": page, "total_count": total }).to_string(),
    )
}

fn handle_clerk(state: &FakeClerkState, method: &str, path: &str, body: &str) -> (u16, String) {
    let scripted = state.scripted_responses.lock().expect("lock").pop_front();
    if let Some(scripted) = scripted {
        return scripted;
    }
    if method == "POST" && path == "/v1/api_keys/verify" {
        return handle_verify(state, body);
    }
    if method == "GET" && path.starts_with("/v1/api_keys?") {
        return handle_list(state, path);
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
