//! Minimal TLS S3-compatible local R2 fixture using `hyper` HTTP/1.1 with an
//! optional per-object GET gate for transport-level streaming verification.

use std::{
    collections::BTreeMap,
    convert::Infallible,
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::body::Body;
use base64::{Engine as _, prelude::BASE64_STANDARD};
use http::{HeaderMap, Method, Request, Response, StatusCode, header};
use hyper::{body::Incoming, server::conn::http1, service::service_fn};
use hyper_util::rt::TokioIo;
use tokio::{
    net::TcpListener,
    sync::{Notify, oneshot},
    task::JoinHandle,
};

pub(super) const HOST: &str = "00000000000000000000000000000000.r2.cloudflarestorage.com";

type Gate = Arc<Mutex<Option<(String, Arc<Notify>)>>>;
type Objects = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

pub(super) struct LocalR2 {
    pub(super) client: reqwest::Client,
    pub(super) objects: Objects,
    gate: Gate,
    stop: Option<oneshot::Sender<()>>,
    worker: Option<JoinHandle<()>>,
}

impl LocalR2 {
    pub(super) async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind local r2");
        let address: SocketAddr = listener.local_addr().expect("r2 addr");
        let (root, acceptor) = afd_fleet::test_util::tls::server(HOST);
        #[expect(
            clippy::disallowed_methods,
            reason = "fixture pins ephemeral CA hostname to loopback listener"
        )]
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .retry(reqwest::retry::never())
            .timeout(Duration::from_secs(5))
            .add_root_certificate(root)
            .resolve(HOST, address)
            .build()
            .expect("pinned r2 client");
        let objects: Objects = Arc::new(Mutex::new(BTreeMap::new()));
        let gate: Gate = Arc::new(Mutex::new(None));
        let (stop, mut stopped) = oneshot::channel();
        let (store, gate_ref) = (Arc::clone(&objects), Arc::clone(&gate));
        let worker = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut stopped => break,
                    accepted = listener.accept() => {
                        let Ok((stream, _)) = accepted else { break; };
                        let (acc, st, gt) = (acceptor.clone(), Arc::clone(&store), Arc::clone(&gate_ref));
                        tokio::spawn(async move {
                            if let Ok(tls) = acc.accept(stream).await {
                                let svc = service_fn(move |req| handle(req, Arc::clone(&st), Arc::clone(&gt)));
                                let _done = http1::Builder::new().serve_connection(TokioIo::new(tls), svc).await;
                            }
                        });
                    }
                }
            }
        });
        Self {
            client,
            objects,
            gate,
            stop: Some(stop),
            worker: Some(worker),
        }
    }

    /// Blocks `GET` requests whose object key ends with `suffix` until notified.
    pub(super) fn hold_get(&self, suffix: &str) -> Arc<Notify> {
        let notify = Arc::new(Notify::new());
        *self.gate.lock().expect("gate lock") = Some((suffix.to_owned(), Arc::clone(&notify)));
        notify
    }

    pub(super) fn clear_gate(&self) {
        *self.gate.lock().expect("gate lock") = None;
    }

    pub(super) async fn finish(mut self) {
        if let Some(stop) = self.stop.take() {
            let _sent = stop.send(());
        }
        if let Some(worker) = self.worker.take() {
            let _done = tokio::time::timeout(Duration::from_secs(5), worker).await;
        }
    }
}

impl Drop for LocalR2 {
    fn drop(&mut self) {
        if let Some(worker) = self.worker.take() {
            worker.abort();
        }
    }
}

async fn handle(
    req: Request<Incoming>,
    objects: Objects,
    gate: Gate,
) -> Result<Response<Body>, Infallible> {
    let method = req.method().clone();
    let path = req.uri().path().to_owned();
    let query = req.uri().query().unwrap_or_default().to_owned();
    let headers = req.headers().clone();
    let Ok(body) = axum::body::to_bytes(Body::new(req.into_body()), 16 * 1024 * 1024).await else {
        return Ok(reply(StatusCode::BAD_REQUEST, "text/plain", Vec::new()));
    };
    if method == Method::GET {
        let waiter = {
            let guard = gate.lock().expect("gate lock");
            guard.as_ref().and_then(|(suffix, notify)| {
                path.ends_with(suffix.as_str()).then(|| Arc::clone(notify))
            })
        };
        if let Some(notify) = waiter {
            notify.notified().await;
        }
    }
    let key = path.trim_start_matches('/').to_owned();
    let response = match method {
        Method::PUT => handle_put(key, &headers, body.to_vec(), &objects),
        Method::GET => {
            let found = objects.lock().expect("r2 lock").get(&key).cloned();
            found.map_or_else(
                || reply(StatusCode::NOT_FOUND, "application/xml", Vec::new()),
                |bytes| reply(StatusCode::OK, "application/octet-stream", bytes),
            )
        }
        Method::DELETE => {
            objects.lock().expect("r2 lock").remove(&key);
            reply(StatusCode::NO_CONTENT, "text/plain", Vec::new())
        }
        Method::POST if query.contains("delete") => handle_delete_batch(&key, &body, &objects),
        _ => reply(StatusCode::METHOD_NOT_ALLOWED, "text/plain", Vec::new()),
    };
    Ok(response)
}

fn handle_put(
    key: String,
    headers: &HeaderMap,
    body: Vec<u8>,
    objects: &Objects,
) -> Response<Body> {
    if let Some(expected) = headers
        .get("x-amz-checksum-sha256")
        .and_then(|v| v.to_str().ok())
    {
        let digest = hex::decode(af_core::etag::sha256_hex(&body)).expect("hex sha256");
        if BASE64_STANDARD.encode(digest) != expected {
            return reply(StatusCode::BAD_REQUEST, "application/xml", Vec::new());
        }
    }
    let mut guard = objects.lock().expect("r2 lock");
    let create_only = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        == Some("*");
    if create_only && guard.contains_key(&key) {
        return reply(
            StatusCode::PRECONDITION_FAILED,
            "application/xml",
            Vec::new(),
        );
    }
    guard.insert(key, body);
    reply(StatusCode::OK, "text/plain", Vec::new())
}

#[derive(serde::Deserialize)]
enum DeleteDocument {
    Delete(DeleteBatch),
}

#[derive(serde::Deserialize)]
struct DeleteBatch {
    #[serde(rename = "Object", default)]
    objects: Vec<DeleteObject>,
}

#[derive(serde::Deserialize)]
struct DeleteObject {
    #[serde(rename = "Key")]
    key: String,
}

fn handle_delete_batch(bucket: &str, body: &[u8], objects: &Objects) -> Response<Body> {
    let xml = std::str::from_utf8(body).expect("S3 delete XML");
    let DeleteDocument::Delete(batch) =
        quick_xml::de::from_str(xml).expect("structured S3 Delete document");
    let mut out = String::from("<DeleteResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">");
    let mut guard = objects.lock().expect("r2 lock");
    for DeleteObject { key } in batch.objects {
        guard.remove(&format!("{bucket}/{key}"));
        out.push_str("<Deleted><Key>");
        out.push_str(&key);
        out.push_str("</Key></Deleted>");
    }
    drop(guard);
    out.push_str("</DeleteResult>");
    reply(StatusCode::OK, "application/xml", out.into_bytes())
}

fn reply(status: StatusCode, content_type: &'static str, body: Vec<u8>) -> Response<Body> {
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::ETAG, "\"fixture-etag\"")
        .header(header::CONTENT_LENGTH, body.len())
        .body(Body::from(body))
        .expect("fixture response")
}
