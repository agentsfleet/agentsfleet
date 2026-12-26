//! One scripted exchange: the request read off the TLS stream, checked against
//! the reply scripted for it, and answered.
#![expect(
    clippy::expect_used,
    reason = "test support: a request the script did not expect is a failed test"
)]

use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::Mutex,
};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio_rustls::server::TlsStream;

/// Reads one request, answers it from the script and records it.
pub(super) async fn respond(
    stream: &mut TlsStream<tokio::net::TcpStream>,
    (replies, received): (&Mutex<VecDeque<Value>>, &Mutex<Vec<String>>),
    exchange: &Mutex<Option<super::exchange::Exchange>>,
    on_request: &Mutex<Option<super::RequestHook>>,
    token: &str,
) {
    let request = read(stream).await;
    let hook_future = on_request
        .lock()
        .expect("request hook")
        .as_ref()
        .map(|hook| hook(request.method.clone(), request.path.clone()));
    if let Some(future) = hook_future {
        future.await;
    }
    received
        .lock()
        .expect("received")
        .push(format!("{} {}", request.method, request.path));
    let app = exchange
        .lock()
        .expect("App API state")
        .as_mut()
        .and_then(|app| app.respond(&request));
    let reply = app.unwrap_or_else(|| evidence(&request, replies, token));
    let status = reply
        .get("fixture_http_status")
        .and_then(Value::as_u64)
        .unwrap_or(200);
    let body =
        serde_json::to_vec(reply.get("fixture_http_body").unwrap_or(&reply)).expect("response");
    let retry = reply
        .get("fixture_retry_after")
        .and_then(Value::as_u64)
        .map_or_else(String::new, |seconds| format!("Retry-After: {seconds}\r\n"));
    let header = format!(
        "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n{retry}\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await.expect("headers");
    stream.write_all(&body).await.expect("body");
    // The client has its whole answer by its length, and may hang up first.
    let _hung_up = stream.shutdown().await;
}

fn evidence(request: &Request, replies: &Mutex<VecDeque<Value>>, token: &str) -> Value {
    let reply = replies
        .lock()
        .expect("replies")
        .pop_front()
        .expect("no extra network request");
    if let Some(expected) = reply.get("fixture_request") {
        assert_eq!(
            request.method,
            expected
                .pointer("/method")
                .expect("fixture method")
                .as_str()
                .expect("method")
        );
        assert_eq!(
            request.path,
            expected
                .pointer("/path")
                .expect("fixture path")
                .as_str()
                .expect("path")
        );
        assert_eq!(request.authorization, format!("Bearer {token}"));
        if let Some(body) = expected.get("body") {
            assert_eq!(
                &serde_json::from_slice::<Value>(&request.body).expect("request JSON"),
                body
            );
        }
        if expected.get("publication").is_some() {
            publication_request(request, expected);
        }
        reply
            .pointer("/response")
            .expect("fixture response")
            .clone()
    } else {
        history_request(request, token);
        reply
    }
}

fn publication_request(request: &Request, expected: &Value) {
    let body: Value = serde_json::from_slice(&request.body).expect("mutation body");
    assert!(
        body.pointer("/query")
            .expect("fixture query")
            .as_str()
            .expect("mutation")
            .starts_with("mutation(")
    );
    let input = body.pointer("/variables/input").expect("fixture input");
    let expected_head = expected
        .get("expected_head")
        .and_then(Value::as_str)
        .map_or_else(|| "0".repeat(40), str::to_owned);
    assert_eq!(
        (*input
            .pointer("/expectedHeadOid")
            .expect("fixture expectedHeadOid")),
        expected_head
    );
    assert_eq!(
        (*input.pointer("/branch").expect("fixture branch")),
        json!({"repositoryNameWithOwner":"example/linkwarden","branchName":"repair"})
    );
    let expected_changes = expected.get("file_changes").cloned().unwrap_or_else(
        || json!({"additions":[{"path":"README.md","contents":"Zml4"}],"deletions":[]}),
    );
    assert_eq!(
        (*input.pointer("/fileChanges").expect("fixture fileChanges")),
        expected_changes
    );
    let identity = input
        .pointer("/clientMutationId")
        .expect("fixture clientMutationId")
        .as_str()
        .expect("native receipt identity");
    af_core::id::Uuid7::parse(identity).expect("native UUID7");
    assert_eq!(
        (*input.pointer("/message/body").expect("fixture body")),
        format!("agentsfleet-effect:{identity}")
    );
}

fn history_request(request: &Request, token: &str) {
    assert_eq!(request.method, "POST");
    assert_eq!(request.path, "/graphql");
    assert_eq!(request.authorization, format!("Bearer {token}"));
    let body: Value = serde_json::from_slice(&request.body).expect("native GraphQL request");
    let mut variables = body
        .pointer("/variables")
        .expect("fixture variables")
        .clone();
    let since = variables
        .pointer_mut("/since")
        .map(Value::take)
        .expect("the history starts when the publication was recorded");
    since
        .as_str()
        .expect("an instant")
        .parse::<jiff::Timestamp>()
        .expect("an RFC 3339 instant");
    assert_eq!(
        variables,
        json!({"owner":"example","name":"linkwarden","branch":"refs/heads/repair","since":null,"after":null})
    );
    let query = body
        .pointer("/query")
        .expect("fixture query")
        .as_str()
        .expect("query");
    assert!(
        query.starts_with("query("),
        "reconciliation must not issue mutation"
    );
    assert!(query.contains("history(first:100,since:$since,after:$after)"));
}

pub(super) struct Request {
    pub(super) method: String,
    pub(super) path: String,
    pub(super) authorization: String,
    pub(super) body: Vec<u8>,
}
async fn read(stream: &mut TlsStream<tokio::net::TcpStream>) -> Request {
    let mut bytes = Vec::new();
    let (end, length, method, path, authorization) = loop {
        let mut chunk = [0; 4096];
        let count = stream.read(&mut chunk).await.expect("request bytes");
        assert!(count > 0, "complete request headers");
        bytes.extend_from_slice(chunk.get(..count).expect("read stays within chunk"));
        assert!(bytes.len() < 32 * 1024, "fixture request bounded");
        if let Some(end) = bytes.windows(4).position(|part| part == b"\r\n\r\n") {
            let (length, method, path, authorization) =
                headers(bytes.get(..end).expect("located header delimiter"));
            break (end + 4, length, method, path, authorization);
        }
    };
    while bytes.len() - end < length {
        let mut chunk = [0; 4096];
        let count = stream.read(&mut chunk).await.expect("body bytes");
        assert!(count > 0, "complete request body");
        bytes.extend_from_slice(chunk.get(..count).expect("read stays within chunk"));
    }
    Request {
        method,
        path,
        authorization,
        body: bytes
            .get(end..end + length)
            .expect("complete bounded request body")
            .to_vec(),
    }
}

fn headers(bytes: &[u8]) -> (usize, String, String, String) {
    let header = std::str::from_utf8(bytes).expect("HTTP header");
    let mut lines = header.lines();
    let first = lines
        .next()
        .expect("request line")
        .split_whitespace()
        .collect::<Vec<_>>();
    let headers = lines
        .filter_map(|line| line.split_once(':'))
        .map(|(k, v)| (k.to_ascii_lowercase(), v.trim().to_owned()))
        .collect::<BTreeMap<_, _>>();
    let length = headers
        .get("content-length")
        .map_or(0, |value| value.parse::<usize>().expect("body size"));
    assert!(length < 8192, "small real transport fixture");
    (
        length,
        first.first().expect("request method").to_string(),
        first.get(1).expect("request path").to_string(),
        headers
            .get("authorization")
            .cloned()
            .expect("native bearer authorization"),
    )
}
