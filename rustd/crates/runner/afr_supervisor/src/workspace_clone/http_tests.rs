//! The fetch over HTTP, against `git http-backend` behind a listener that
//! answers only the credentials the token makes: the transport production
//! fetches GitHub through, less its TLS. `file://` never sends a header, so
//! only these prove the token reaches the origin at all.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use afr_tools::sandbox::Checkout;
use axum::body::{Body, Bytes};
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, WWW_AUTHENTICATE};
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use axum::response::Response;
use base64::Engine as _;
use tokio_util::sync::CancellationToken;

use super::tests::{BASE, Fixture, NAME, ORIGINS, OWNER, REPOSITORY, SCOPE, TOKEN};
use super::{Fetched, GitForge as _, GitHub, Mirrors, Request};
use crate::test_support::head;

/// The sandbox the canary's stage is made for.
const SCOPE_ID: &str = "01890a5d-ac96-774b-bcce-b302099a805a";
/// The run each test checks out for first.
const FIRST_RUN: &str = "run_1";
/// The status line a CGI program writes in place of HTTP's.
const CGI_STATUS: &str = "Status";
/// Where the CGI program's headers end and its body begins.
const HEAD_END: &[u8] = b"\r\n\r\n";

/// What the listener counted: requests it served, and requests it refused.
#[derive(Debug, Default)]
struct Seen {
    served: AtomicUsize,
    refused: AtomicUsize,
}

/// The `Authorization` value GitHub reads an installation token from over
/// git's HTTPS, spelled out from its documented form.
fn credentials(token: &str) -> String {
    let pair = format!("x-access-token:{token}");
    format!(
        "Basic {}",
        base64::engine::general_purpose::STANDARD.encode(pair)
    )
}

/// Serves the repositories under `root` through `git http-backend` to a
/// client presenting exactly `expected`; its base URL, and its counts.
async fn origin(root: PathBuf, expected: String) -> (String, Arc<Seen>) {
    let seen = Arc::new(Seen::default());
    let counts = Arc::clone(&seen);
    let app = axum::Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
            let (root, expected, counts) = (root.clone(), expected.clone(), Arc::clone(&counts));
            async move {
                let presented = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());
                if presented != Some(expected.as_str()) {
                    counts.refused.fetch_add(1, Ordering::SeqCst);
                    return Response::builder()
                        .status(StatusCode::UNAUTHORIZED)
                        .header(WWW_AUTHENTICATE, "Basic realm=\"git\"")
                        .body(Body::empty())
                        .unwrap();
                }
                counts.served.fetch_add(1, Ordering::SeqCst);
                tokio::task::spawn_blocking(move || backend(&root, &method, &uri, &headers, &body))
                    .await
                    .unwrap()
            }
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{address}/"), seen)
}

/// One request through `git http-backend`, run as the CGI program it is.
fn backend(root: &Path, method: &Method, uri: &Uri, headers: &HeaderMap, body: &Bytes) -> Response {
    let header = |name: &str| {
        headers
            .get(name)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_owned()
    };
    let mut child = Command::new("git")
        .arg("http-backend")
        .env("GIT_PROJECT_ROOT", root)
        .env("GIT_HTTP_EXPORT_ALL", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("REQUEST_METHOD", method.as_str())
        .env("PATH_INFO", uri.path())
        .env("QUERY_STRING", uri.query().unwrap_or_default())
        .env("CONTENT_TYPE", header(CONTENT_TYPE.as_str()))
        .env("CONTENT_LENGTH", body.len().to_string())
        .env("HTTP_CONTENT_ENCODING", header("content-encoding"))
        .env("GIT_PROTOCOL", header("git-protocol"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(body).unwrap();
    let output = child.wait_with_output().unwrap();
    let end = output
        .stdout
        .windows(HEAD_END.len())
        .position(|window| window == HEAD_END)
        .unwrap();
    let mut response = Response::builder();
    for line in String::from_utf8_lossy(&output.stdout[..end]).lines() {
        let (name, value) = line.split_once(": ").unwrap();
        response = if name == CGI_STATUS {
            response.status(value[..3].parse::<u16>().unwrap())
        } else {
            response.header(name, value)
        };
    }
    let rest = output.stdout[end + HEAD_END.len()..].to_vec();
    response.body(Body::from(rest)).unwrap()
}

/// Checks [`REPOSITORY`] out into `workspace` from `mirrors`, presenting
/// [`TOKEN`].
async fn check_out(mirrors: &Mirrors, workspace: &Path) -> crate::error::Result<Fetched> {
    let request = Request {
        scope: SCOPE,
        checkout: Checkout {
            provider: "github",
            origin: None,
            repository: REPOSITORY,
            owner: OWNER,
            name: NAME,
            base: Some(BASE),
        },
        token: TOKEN,
        expected_head: None,
    };
    mirrors
        .check_out(request, workspace, &CancellationToken::new())
        .await
}

#[tokio::test(flavor = "multi_thread")]
async fn the_fetch_presents_the_token_as_basic_credentials() {
    let fixture = Fixture::new();
    let root = fixture.root.path().join(ORIGINS);
    let (url, seen) = origin(root, credentials(TOKEN)).await;
    let mirrors = Mirrors::new(fixture.root.path().join("http"), url);
    let first = fixture.workspace(FIRST_RUN);
    let second = fixture.workspace("run_2");

    let cloned = check_out(&mirrors, &first).await.unwrap();
    let fetched = check_out(&mirrors, &second).await.unwrap();

    assert_eq!((cloned, fetched), (Fetched::Cloned, Fetched::Unchanged));
    assert_eq!(
        seen.refused.load(Ordering::SeqCst),
        0,
        "every request carried it"
    );
    assert!(seen.served.load(Ordering::SeqCst) >= 2, "{seen:?}");
    assert_eq!(
        head(&second.join(NAME), "HEAD"),
        head(&fixture.remote(), BASE)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_token_the_origin_refuses_fails_the_fetch() {
    let fixture = Fixture::new();
    let root = fixture.root.path().join(ORIGINS);
    let (url, seen) = origin(root, credentials("ghs_someOtherToken")).await;
    let mirrors = Mirrors::new(fixture.root.path().join("http"), url);

    let refused = check_out(&mirrors, &fixture.workspace(FIRST_RUN))
        .await
        .unwrap_err();

    assert!(refused.to_string().contains("fetched"), "{refused}");
    assert_eq!(
        seen.refused.load(Ordering::SeqCst),
        1,
        "HTTP 401 is permanent and must never be retried"
    );
    assert_eq!(seen.served.load(Ordering::SeqCst), 0, "nothing was served");
}

#[tokio::test(flavor = "multi_thread")]
async fn transient_origin_503_retries_fetch_and_recovers() {
    let fixture = Fixture::new();
    let root = fixture.root.path().join(ORIGINS);
    let expected = credentials(TOKEN);
    let attempts = Arc::new(AtomicUsize::new(0));
    let seen = Arc::new(Seen::default());
    let (counts, hits) = (Arc::clone(&seen), Arc::clone(&attempts));
    let app = axum::Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, body: Bytes| {
            let (root, expected, counts, hits) = (
                root.clone(),
                expected.clone(),
                Arc::clone(&counts),
                Arc::clone(&hits),
            );
            async move {
                let presented = headers.get(AUTHORIZATION).and_then(|v| v.to_str().ok());
                if presented != Some(expected.as_str()) {
                    counts.refused.fetch_add(1, Ordering::SeqCst);
                    return Response::builder()
                        .status(StatusCode::UNAUTHORIZED)
                        .body(Body::empty())
                        .unwrap();
                }
                if hits.fetch_add(1, Ordering::SeqCst) < 2 {
                    return Response::builder()
                        .status(StatusCode::SERVICE_UNAVAILABLE)
                        .body(Body::empty())
                        .unwrap();
                }
                counts.served.fetch_add(1, Ordering::SeqCst);
                tokio::task::spawn_blocking(move || backend(&root, &method, &uri, &headers, &body))
                    .await
                    .unwrap()
            }
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let mirrors = Mirrors::new(fixture.root.path().join("http-retry"), url);

    let cloned = check_out(&mirrors, &fixture.workspace(FIRST_RUN))
        .await
        .unwrap();
    assert_eq!(cloned, Fetched::Cloned);
    assert!(
        attempts.load(Ordering::SeqCst) >= 3,
        "two transient 503s were retried before succeeding"
    );
    assert!(seen.served.load(Ordering::SeqCst) >= 1);

    // Direct error-classifier assertions for permanent vs transient fetch errors.
    for permanent in [
        "Received HTTP status 401",
        "Received HTTP status 403",
        "Received HTTP status 404",
        "failed to fetch https://github.com/org/service-404.git: Received HTTP status 404",
        "The requested URL returned error: 403",
    ] {
        let err = std::io::Error::other(permanent);
        assert!(
            !super::is_transient_fetch_error("https://github.com/o/r.git", &err),
            "{permanent} must not retry"
        );
    }
    // Repository paths containing digits like `service-404` must not suppress
    // retries on genuine transient transport or 5xx errors.
    for transient in [
        "Received HTTP status 503",
        "Operation too slow. Less than 1024 bytes/sec transferred",
        "connection reset by peer",
        "failed to fetch https://github.com/org/service-404.git: connection reset by peer",
        "failed to fetch https://github.com/org/service-404.git: Received HTTP status 503",
    ] {
        let err = std::io::Error::other(transient);
        assert!(
            super::is_transient_fetch_error("https://github.com/org/service-404.git", &err),
            "{transient} should retry"
        );
        assert!(
            !super::is_transient_fetch_error("file:///tmp/repo.git", &err),
            "local file:// fetches never retry"
        );
    }
    let interrupted = std::io::Error::new(std::io::ErrorKind::Interrupted, "timed out");
    assert!(
        !super::is_transient_fetch_error("https://github.com/o/r.git", &interrupted),
        "ErrorKind::Interrupted cancellation must never retry"
    );
}

/// A guest agent that keeps every byte imported into it, and runs nothing.
#[derive(Debug, Default)]
struct Recorder {
    imported: parking_lot::Mutex<Vec<u8>>,
}

#[async_trait::async_trait]
impl afr_guest_client::GuestAgent for Recorder {
    async fn spawn(
        &self,
        _spawn: &afr_guest_client::Spawn,
    ) -> af_guest_wire::Result<afr_guest_client::Process> {
        Err(std::io::Error::other("the recorder runs nothing").into())
    }

    async fn write(
        &self,
        _process: afr_guest_client::ProcessId,
        _data: Bytes,
    ) -> af_guest_wire::Result<()> {
        Ok(())
    }

    async fn kill(&self, _process: afr_guest_client::ProcessId) -> af_guest_wire::Result<()> {
        Ok(())
    }

    async fn import(
        &self,
        _at: &str,
        tree: &mut (dyn tokio::io::AsyncRead + Send + Unpin),
    ) -> af_guest_wire::Result<af_guest_wire::Imported> {
        let mut stream = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(tree, &mut stream).await?;
        self.imported.lock().extend_from_slice(&stream);
        Ok(af_guest_wire::Imported::default())
    }

    async fn import_stream_open(
        &self,
        _at: &str,
        _clean_target: bool,
    ) -> af_guest_wire::Result<u64> {
        Ok(1)
    }

    async fn import_stream_entry(
        &self,
        _transfer_id: u64,
        path: &str,
        _mode: u32,
        entry: af_guest_wire::protocol::ImportEntryKind<'_>,
    ) -> af_guest_wire::Result<()> {
        let mut guard = self.imported.lock();
        guard.extend_from_slice(path.as_bytes());
        guard.push(b'\n');
        match entry {
            af_guest_wire::protocol::ImportEntryKind::Symlink { target } => {
                guard.extend_from_slice(target.as_bytes());
            }
            af_guest_wire::protocol::ImportEntryKind::Hardlink { source } => {
                guard.extend_from_slice(source.as_bytes());
            }
            af_guest_wire::protocol::ImportEntryKind::Directory
            | af_guest_wire::protocol::ImportEntryKind::File { .. } => {}
        }
        Ok(())
    }

    async fn import_stream_chunk(
        &self,
        _transfer_id: u64,
        data: Bytes,
    ) -> af_guest_wire::Result<()> {
        self.imported.lock().extend_from_slice(&data);
        Ok(())
    }

    async fn import_stream_hole(&self, _transfer_id: u64, bytes: u64) -> af_guest_wire::Result<()> {
        let len = usize::try_from(bytes).unwrap_or(0);
        let mut guard = self.imported.lock();
        let next = guard.len() + len;
        guard.resize(next, 0);
        Ok(())
    }

    async fn import_stream_commit(
        &self,
        _transfer_id: u64,
    ) -> af_guest_wire::Result<af_guest_wire::Imported> {
        Ok(af_guest_wire::Imported::default())
    }

    async fn import_stream_abort(&self, _transfer_id: u64) -> af_guest_wire::Result<()> {
        Ok(())
    }
}

// Value: protects=the fetch token stays in the host mirror; fails_when=any
// imported byte, the working copy's `.git/config` included, carries the token
// or the header it rides;
#[tokio::test(flavor = "multi_thread")]
async fn test_the_checkout_stream_carries_no_fetch_token() {
    const CANARY: &str = "ghs_canaryTokenThatMustNeverCross";
    let fixture = Fixture::new();
    let (url, seen) = origin(fixture.root.path().join(ORIGINS), credentials(CANARY)).await;
    let mirrors = Mirrors::new(fixture.root.path().join("http"), url);
    let staging = crate::staging::Staging::sweep(&fixture.root.path().join("staging")).unwrap();
    let staged = staging
        .stage(&af_core::id::Uuid7::parse(SCOPE_ID).unwrap())
        .unwrap();
    let recorder = Recorder::default();
    let request = Request {
        scope: SCOPE,
        checkout: Checkout {
            provider: "github",
            origin: None,
            repository: REPOSITORY,
            owner: OWNER,
            name: NAME,
            base: Some(BASE),
        },
        token: CANARY,
        expected_head: None,
    };

    mirrors
        .land(request, &staged, &recorder, &CancellationToken::new())
        .await
        .unwrap();

    let stream = recorder.imported.into_inner();
    assert!(
        seen.served.load(Ordering::SeqCst) >= 1,
        "the canary fetched it"
    );
    let holds = |needle: &[u8]| stream.windows(needle.len()).any(|window| window == needle);
    assert!(holds(b".git/config"), "the working copy's config crossed");
    assert!(holds(b"[remote \"origin\"]"), "with its origin in it");
    for secret in [
        CANARY.to_owned(),
        credentials(CANARY),
        GitHub.authorization_header(CANARY).to_string(),
    ] {
        assert!(!holds(secret.as_bytes()), "the stream carries {secret}");
    }
}
