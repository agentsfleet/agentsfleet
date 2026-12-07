//! Scripted real TLS transport for the fixed GitHub origin; no production URL override.
//!
//! Every request a reply is scripted for is checked against it in order, and a
//! request nothing was scripted for fails the test. The durable-task suites
//! here and `af_e2e`'s booted daemon both publish through it.
#![expect(
    clippy::expect_used,
    clippy::missing_panics_doc,
    reason = "test support: a request the script did not expect is a failed test"
)]

use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::TcpListener,
    sync::oneshot,
    task::JoinHandle,
};
use tokio_rustls::server::TlsStream;
mod exchange;

/// The commit `main`, the scripted pull request's base, points at: no read
/// follows it.
const BASE: &str = "0000000000000000000000000000000000000000";

/// The fixed origin every GitHub call goes to.
pub const HOST: &str = "api.github.com";

/// The installation token the App exchange below mints, and every scripted
/// request carries unless the server was started [`Server::bearing`] another.
pub const TOKEN: &str = "native-test-read-token";

/// A scripted `api.github.com` on an ephemeral loopback listener.
pub struct Server {
    /// A client pinned to this server: its CA trusted, its host resolved here.
    pub client: reqwest::Client,
    root: reqwest::Certificate,
    address: std::net::SocketAddr,
    replies: Arc<Mutex<VecDeque<Value>>>,
    /// Every request read, as `METHOD path`, in arrival order.
    received: Arc<Mutex<Vec<String>>>,
    exchange: Arc<Mutex<Option<exchange::Exchange>>>,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}
impl std::fmt::Debug for Server {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Server")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl Server {
    /// Serves `replies` in order to requests bearing [`TOKEN`].
    pub async fn start(replies: Vec<Value>) -> Self {
        Self::bearing(TOKEN, replies).await
    }

    /// Serves `replies` in order to requests bearing `token`, the one a
    /// booted daemon's exchanger mints.
    pub async fn bearing(token: &'static str, replies: Vec<Value>) -> Self {
        let socket = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("private Github listener");
        let address = socket.local_addr().expect("listener address");
        let (root, tls) = super::tls::server(HOST);
        #[expect(
            clippy::disallowed_methods,
            reason = "fixture pins a generated CA hostname to its own ephemeral listener"
        )]
        let client = pin(
            reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .timeout(Duration::from_secs(5)),
            &root,
            address,
        )
        .build()
        .expect("pinned HTTPS client");
        let replies = Arc::new(Mutex::new(VecDeque::from(replies)));
        let owned = Arc::clone(&replies);
        let received = Arc::new(Mutex::new(Vec::new()));
        let heard = Arc::clone(&received);
        let exchange = Arc::new(Mutex::new(None));
        let app = Arc::clone(&exchange);
        let (stop, mut stopped) = oneshot::channel();
        let worker = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {
                    _ = &mut stopped => break,
                    accepted = socket.accept() => accepted,
                };
                let (socket, _) = accepted.expect("native reader connects");
                let mut stream = tls.accept(socket).await.expect("verified TLS handshake");
                respond(&mut stream, (&owned, &heard), &app, token).await;
            }
        });
        Self {
            client,
            root,
            address,
            replies,
            received,
            exchange,
            stop: Some(stop),
            worker: Some(worker),
        }
    }
    /// `builder`, pinned to this server as [`Self::client`] is: for a caller
    /// that brings its own client's bounds, such as a booted daemon's.
    pub fn pin(&self, builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
        pin(builder, &self.root, self.address)
    }

    /// Answers the App installation read and token mint for `installation`,
    /// verifying each request's JWT against `public_key`.
    pub fn app(&self, installation: u32, public_key: &str, write: bool) {
        let mut exchange = self.exchange.lock().expect("App exchange configuration");
        assert!(exchange.is_none(), "one workspace installation per server");
        *exchange = Some(exchange::Exchange::new(installation, public_key, write));
    }
    /// Scripts one more reply, after those already queued.
    pub fn push(&self, reply: Value) {
        self.replies.lock().expect("replies").push_back(reply);
    }
    /// How many scripted replies no request has taken yet.
    #[must_use]
    pub fn pending(&self) -> usize {
        self.replies.lock().expect("replies").len()
    }

    /// What this server saw, for a test that timed out waiting on it: each
    /// request read, the scripted requests still unmet, and whether the
    /// listener stopped, which before [`Self::finish`] means a request failed
    /// its script and took the listener down with its assertion.
    pub fn evidence(&self) -> String {
        let received = self.received.lock().expect("received").clone();
        let unmet: Vec<String> = self
            .replies
            .lock()
            .expect("replies")
            .iter()
            .map(|reply| {
                reply.get("fixture_request").map_or_else(
                    || "POST /graphql (history)".to_owned(),
                    |request| {
                        let field = |name| request.get(name).and_then(Value::as_str).unwrap_or("?");
                        format!("{} {}", field("method"), field("path"))
                    },
                )
            })
            .collect();
        let stopped = self.worker.as_ref().is_none_or(JoinHandle::is_finished);
        format!(
            "GitHub received {received:#?}; still scripted {unmet:#?}; listener stopped: {stopped}"
        )
    }

    /// Stops the listener and proves every scripted reply was requested.
    pub async fn finish(mut self) {
        self.stop
            .take()
            .expect("stop handle")
            .send(())
            .expect("worker alive");
        tokio::time::timeout(Duration::from_secs(5), self.worker.take().expect("worker"))
            .await
            .expect("bounded shutdown")
            .expect("server assertions");
        if let Some(exchange) = &*self.exchange.lock().expect("App exchange") {
            exchange.finish();
        }
        assert!(
            self.replies.lock().expect("replies").is_empty(),
            "all evidence requests reached transport"
        );
    }
}
impl Drop for Server {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.abort();
        }
    }
}
fn endpoint_at(branch: &str, sha: &str) -> Value {
    json!({"ref": branch, "sha": sha, "repo": {"id": 101, "full_name": "example/linkwarden", "default_branch": "main"}})
}

fn push_gh(server: &Server, method: &str, path: &str, response: &Value) {
    server.push(json!({
        "fixture_request": {"method": method, "path": format!("/repos/example/linkwarden/{path}")},
        "response": response
    }));
}

/// The open pull request 101 of `example/linkwarden` and its unprotected
/// `repair` branch, both at `head`: the head check before a run or a publish.
pub fn script_head_check(server: &Server, head: &str) {
    push_gh(
        server,
        "GET",
        "pulls/101",
        &json!({
            "number": 101, "state": "open", "merged": false,
            "head": endpoint_at("repair", head), "base": endpoint_at("main", BASE)
        }),
    );
    push_gh(
        server,
        "GET",
        "branches/repair",
        &json!({"protected": false, "commit": {"sha": head}}),
    );
}

/// [`script_head_check`], then `head`'s commit read as holding `tree`.
pub fn script_head_moved(server: &Server, head: &str, tree: &str) {
    script_head_check(server, head);
    push_gh(
        server,
        "GET",
        &format!("git/commits/{head}"),
        &json!({"sha": head, "tree": {"sha": tree}}),
    );
}

/// One publication of `file_path` on top of `parent_head`: the head check,
/// the parent's tree, the blob, the new tree and the commit `new_commit`.
#[expect(
    clippy::too_many_arguments,
    reason = "scripted GitHub publication fixture"
)]
pub fn script_publish(
    server: &Server,
    parent_head: &str,
    parent_tree: &str,
    blob_b64: &str,
    blob_sha: &str,
    file_path: &str,
    new_tree: &str,
    new_commit: &str,
) {
    script_head_moved(server, parent_head, parent_tree);
    push_gh(
        server,
        "GET",
        &format!("git/trees/{parent_tree}"),
        &json!({"tree": [], "truncated": false}),
    );
    server.push(json!({
        "fixture_request": {"method": "POST", "path": "/repos/example/linkwarden/git/blobs",
            "body": {"encoding": "base64", "content": blob_b64}},
        "response": {"sha": blob_sha}
    }));
    server.push(json!({
        "fixture_request": {"method": "POST", "path": "/repos/example/linkwarden/git/trees",
            "body": {"base_tree": parent_tree, "tree": [{"path": file_path, "mode": "100644", "type": "blob", "sha": blob_sha}]}},
        "response": {"sha": new_tree}
    }));
    server.push(json!({
        "fixture_request": {
            "method": "POST", "path": "/graphql", "publication": true,
            "expected_head": parent_head,
            "file_changes": {"additions": [{"path": file_path, "contents": blob_b64}], "deletions": []}
        },
        "response": {"data": {"createCommitOnBranch": {"commit": {
            "oid": new_commit, "tree": {"oid": new_tree},
            "parents": {"nodes": [{"oid": parent_head}]}
        }}}}
    }));
}

/// Trusts `root` and resolves [`HOST`] to `address`.
fn pin(
    builder: reqwest::ClientBuilder,
    root: &reqwest::Certificate,
    address: std::net::SocketAddr,
) -> reqwest::ClientBuilder {
    builder
        .add_root_certificate(root.clone())
        .resolve(HOST, address)
}

async fn respond(
    stream: &mut TlsStream<tokio::net::TcpStream>,
    (replies, received): (&Mutex<VecDeque<Value>>, &Mutex<Vec<String>>),
    exchange: &Mutex<Option<exchange::Exchange>>,
    token: &str,
) {
    let request = read(stream).await;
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
    stream.shutdown().await.expect("TLS close");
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
    assert_eq!(
        (*body.pointer("/variables").expect("fixture variables")),
        json!({"owner":"example","name":"linkwarden","branch":"refs/heads/repair"})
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
    assert!(query.contains("history(first:50)"));
}

struct Request {
    method: String,
    path: String,
    authorization: String,
    body: Vec<u8>,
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
