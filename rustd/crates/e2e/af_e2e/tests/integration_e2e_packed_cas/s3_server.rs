//! Local HTTPS S3-compatible bucket fixture for live end-to-end checkpoint
//! verification: honours create-only `If-None-Match: *`, bound SHA-256
//! checksums, presigned GET/PUT, and batch `POST /?delete` (`DeleteObjects`).
#![expect(
    clippy::expect_used,
    reason = "test fixture: broken local TLS or S3 framing must fail the suite loudly"
)]

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::fmt::Write as _;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, to_bytes};
use axum::http::{HeaderValue, Method, Request, Response, StatusCode};
use base64::Engine as _;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;
use tokio_rustls::TlsAcceptor;

/// Tigris global HTTPS S3 host accepted by `CheckpointStorageConfig`.
pub(super) const HOST: &str = "t3.storage.dev";
pub(super) const BUCKET: &str = "checkpoint-test";
pub(super) const CREDENTIAL_NAME: &str = "storage-e2e-packed-cas-s3";
pub(super) const ACCESS_KEY: &str = "e2e-packed-cas-access-key";
pub(super) const SECRET_KEY: &str = "e2e-packed-cas-secret-key";

const S3_NS: &str = "http://s3.amazonaws.com/doc/2006-03-01/";
const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;

#[derive(serde::Deserialize)]
enum DeleteDocument {
    Delete(DeleteBatch),
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteBatch {
    #[serde(rename = "@xmlns")]
    namespace: String,
    #[serde(rename = "Object")]
    objects: Vec<DeleteObject>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DeleteObject {
    #[serde(rename = "Key")]
    key: String,
}

#[derive(Clone)]
struct State {
    objects: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    get_count: Arc<AtomicUsize>,
    put_count: Arc<AtomicUsize>,
    delete_batches: Arc<AtomicUsize>,
}

pub(crate) struct S3Server {
    root: reqwest::Certificate,
    address: SocketAddr,
    state: State,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl S3Server {
    pub(crate) async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local S3 fixture");
        let address = listener.local_addr().expect("S3 listener addr");
        let (root, tls) = afd_fleet::test_util::tls::server(HOST);
        let state = State {
            objects: Arc::new(Mutex::new(BTreeMap::new())),
            get_count: Arc::new(AtomicUsize::new(0)),
            put_count: Arc::new(AtomicUsize::new(0)),
            delete_batches: Arc::new(AtomicUsize::new(0)),
        };
        let (stop, stopped) = oneshot::channel();
        let worker = tokio::spawn(serve_loop(listener, tls, state.clone(), stopped));
        Self {
            root,
            address,
            state,
            stop: Some(stop),
            worker: Some(worker),
        }
    }

    pub(super) fn pin(&self, builder: reqwest::ClientBuilder) -> reqwest::ClientBuilder {
        builder
            .add_root_certificate(self.root.clone())
            .resolve(HOST, self.address)
    }

    pub(crate) fn client(&self) -> reqwest::Client {
        #[expect(
            clippy::disallowed_methods,
            reason = "fixture pins a generated CA hostname to its own ephemeral S3 listener"
        )]
        self.pin(
            reqwest::Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .timeout(Duration::from_secs(30)),
        )
        .build()
        .expect("pinned S3 client")
    }

    pub(super) fn storage_config() -> afd_fleet::durable_task::storage::CheckpointStorageConfig {
        afd_fleet::durable_task::storage::CheckpointStorageConfig {
            endpoint: format!("https://{HOST}"),
            bucket: BUCKET.to_owned(),
            credential_name: CREDENTIAL_NAME.to_owned(),
        }
    }

    pub(crate) fn storage_knob_json() -> String {
        serde_json::json!({
            "endpoint": format!("https://{HOST}"),
            "bucket": BUCKET,
            "credential_name": CREDENTIAL_NAME,
        })
        .to_string()
    }

    pub(super) fn snapshot_objects(&self) -> BTreeMap<String, Vec<u8>> {
        self.state.objects.lock().expect("objects lock").clone()
    }

    pub(crate) fn get_count(&self) -> usize {
        self.state.get_count.load(Ordering::SeqCst)
    }

    pub(crate) fn put_count(&self) -> usize {
        self.state.put_count.load(Ordering::SeqCst)
    }

    pub(super) fn delete_batches(&self) -> usize {
        self.state.delete_batches.load(Ordering::SeqCst)
    }

    pub(super) async fn finish(mut self) {
        if let Some(stop) = self.stop.take() {
            let _sent = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _joined = tokio::time::timeout(Duration::from_secs(5), worker).await;
        }
    }
}

impl Drop for S3Server {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.abort();
        }
    }
}

async fn serve_loop(
    listener: TcpListener,
    tls: TlsAcceptor,
    state: State,
    mut stopped: oneshot::Receiver<()>,
) {
    loop {
        let accepted = tokio::select! {
            _ = &mut stopped => break,
            conn = listener.accept() => conn,
        };
        let Ok((socket, _addr)) = accepted else {
            break;
        };
        let tls = tls.clone();
        let state = state.clone();
        tokio::spawn(async move {
            let Ok(stream) = tls.accept(socket).await else {
                return;
            };
            let service = service_fn(move |request: Request<Incoming>| {
                let state = state.clone();
                async move { Ok::<_, Infallible>(handle(request, state).await) }
            });
            let _served = hyper::server::conn::http1::Builder::new()
                .keep_alive(true)
                .serve_connection(TokioIo::new(stream), service)
                .await;
        });
    }
}

async fn handle(request: Request<Incoming>, state: State) -> Response<Body> {
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let query = request.uri().query().unwrap_or_default().to_owned();
    let create_only = request
        .headers()
        .get("if-none-match")
        .and_then(|v| v.to_str().ok())
        == Some("*");
    let checksum = request
        .headers()
        .get("x-amz-checksum-sha256")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    let body = to_bytes(Body::new(request.into_body()), MAX_BODY_BYTES)
        .await
        .expect("bounded S3 request body")
        .to_vec();

    match method {
        Method::PUT => handle_put(&state, path, body, create_only, checksum.as_deref()),
        Method::GET => handle_get(&state, &path),
        Method::HEAD => handle_head(&state, &path),
        Method::DELETE => {
            state.objects.lock().expect("objects lock").remove(&path);
            empty_response(StatusCode::NO_CONTENT)
        }
        Method::POST if query == "delete" => handle_bulk_delete(&state, &path, &body),
        _ => empty_response(StatusCode::METHOD_NOT_ALLOWED),
    }
}

fn handle_put(
    state: &State,
    path: String,
    body: Vec<u8>,
    create_only: bool,
    checksum: Option<&str>,
) -> Response<Body> {
    if let Some(bound) = checksum {
        let digest = hex::decode(af_core::etag::sha256_hex(&body)).expect("hex sha256");
        let encoded = base64::prelude::BASE64_STANDARD.encode(digest);
        if bound != encoded {
            return response_with_body(StatusCode::BAD_REQUEST, b"BadDigest".to_vec());
        }
    }
    let mut objects = state.objects.lock().expect("objects lock");
    if create_only && objects.contains_key(&path) {
        return empty_response(StatusCode::PRECONDITION_FAILED);
    }
    objects.insert(path, body);
    state.put_count.fetch_add(1, Ordering::SeqCst);
    empty_response(StatusCode::OK)
}

fn handle_get(state: &State, path: &str) -> Response<Body> {
    state.get_count.fetch_add(1, Ordering::SeqCst);
    let found = state
        .objects
        .lock()
        .expect("objects lock")
        .get(path)
        .cloned();
    found.map_or_else(
        || empty_response(StatusCode::NOT_FOUND),
        |bytes| response_with_body(StatusCode::OK, bytes),
    )
}

fn handle_head(state: &State, path: &str) -> Response<Body> {
    let len = state
        .objects
        .lock()
        .expect("objects lock")
        .get(path)
        .map(Vec::len);
    len.map_or_else(
        || empty_response(StatusCode::NOT_FOUND),
        |len| {
            let mut resp = empty_response(StatusCode::OK);
            resp.headers_mut().insert(
                axum::http::header::CONTENT_LENGTH,
                HeaderValue::from_str(&len.to_string()).expect("content-length"),
            );
            resp
        },
    )
}

fn handle_bulk_delete(state: &State, path: &str, body: &[u8]) -> Response<Body> {
    assert_eq!(
        path,
        format!("/{BUCKET}"),
        "delete targets configured bucket"
    );
    let xml = std::str::from_utf8(body).expect("S3 DeleteObjects UTF-8 XML");
    let DeleteDocument::Delete(batch) =
        quick_xml::de::from_str(xml).expect("parse S3 DeleteObjects document");
    assert_eq!(batch.namespace, S3_NS, "S3 delete namespace");
    assert!(
        (1..=1000).contains(&batch.objects.len()),
        "non-empty bounded batch"
    );
    let mut objects = state.objects.lock().expect("objects lock");
    let mut reply = format!("<DeleteResult xmlns=\"{S3_NS}\">");
    for DeleteObject { key } in batch.objects {
        objects.remove(&format!("/{BUCKET}/{key}"));
        write!(reply, "<Deleted><Key>{key}</Key></Deleted>").expect("write XML");
    }
    reply.push_str("</DeleteResult>");
    state.delete_batches.fetch_add(1, Ordering::SeqCst);
    response_with_body(StatusCode::OK, reply.into_bytes())
}

fn empty_response(status: StatusCode) -> Response<Body> {
    response_with_body(status, Vec::new())
}

fn response_with_body(status: StatusCode, body: Vec<u8>) -> Response<Body> {
    let len = body.len();
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    response.headers_mut().insert(
        axum::http::header::CONTENT_LENGTH,
        HeaderValue::from_str(&len.to_string()).expect("content-length header"),
    );
    response.headers_mut().insert(
        axum::http::header::ETAG,
        HeaderValue::from_static("\"e2e-packed-cas-etag\""),
    );
    response
}
