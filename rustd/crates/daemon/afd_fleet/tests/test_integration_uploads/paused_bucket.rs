//! Concurrent HTTPS S3 test double that pauses one object PUT mid-flight.
#![expect(
    clippy::expect_used,
    reason = "integration test double fails loudly on unexpected I/O"
)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::sync::Notify;

use crate::test_integration_durable_tasks::decisions::checkpoint_server::HOST;

pub(super) struct PausedBucket {
    pub(super) client: reqwest::Client,
    pub(super) objects: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    pause_next: Arc<Mutex<bool>>,
    pub(super) put_arrived: Arc<Notify>,
    pub(super) release_put: Arc<Notify>,
}

struct ParsedRequest {
    method: String,
    path: String,
    create_only: bool,
    has_checksum: bool,
    body: Vec<u8>,
}

impl PausedBucket {
    pub(super) async fn start() -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let (root, tls) = afd_fleet::test_util::tls::server(HOST);
        #[expect(
            clippy::disallowed_methods,
            reason = "fixture pins generated CA to local listener"
        )]
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .add_root_certificate(root)
            .resolve(HOST, addr)
            .build()
            .expect("client");
        let objects = Arc::new(Mutex::new(BTreeMap::new()));
        let pause_next = Arc::new(Mutex::new(false));
        let put_arrived = Arc::new(Notify::new());
        let release_put = Arc::new(Notify::new());
        let (o, p, arrived, release) = (
            Arc::clone(&objects),
            Arc::clone(&pause_next),
            Arc::clone(&put_arrived),
            Arc::clone(&release_put),
        );
        tokio::spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let (tls, o, p, arrived, release) = (
                    tls.clone(),
                    Arc::clone(&o),
                    Arc::clone(&p),
                    Arc::clone(&arrived),
                    Arc::clone(&release),
                );
                tokio::spawn(async move {
                    if let Ok(mut s) = tls.accept(tcp).await {
                        handle_s3(&mut s, &o, &p, &arrived, &release).await;
                    }
                });
            }
        });
        Self {
            client,
            objects,
            pause_next,
            put_arrived,
            release_put,
        }
    }

    pub(super) fn arm_pause_next_object_put(&self) {
        *self.pause_next.lock().expect("pause flag") = true;
    }
}

fn parse_head(head: &str) -> (String, String, usize, bool, bool) {
    let mut lines = head.lines();
    let mut first = lines.next().unwrap_or_default().split_whitespace();
    let method = first.next().unwrap_or_default().to_owned();
    let path = first
        .next()
        .unwrap_or_default()
        .split('?')
        .next()
        .unwrap_or_default()
        .to_owned();
    let (mut content_len, mut create_only, mut has_checksum) = (0_usize, false, false);
    for (k, v) in lines.filter_map(|line| line.split_once(':')) {
        if k.eq_ignore_ascii_case("content-length") {
            content_len = v.trim().parse().unwrap_or(0);
        } else if k.eq_ignore_ascii_case("if-none-match") && v.trim() == "*" {
            create_only = true;
        } else if k.eq_ignore_ascii_case("x-amz-checksum-sha256") {
            has_checksum = true;
        }
    }
    (method, path, content_len, create_only, has_checksum)
}

async fn read_request<S: tokio::io::AsyncRead + Unpin>(stream: &mut S) -> Option<ParsedRequest> {
    let mut raw = Vec::new();
    let mut chunk = [0_u8; 4096];
    let header_end = loop {
        let n = stream.read(&mut chunk).await.expect("read");
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(chunk.get(..n).expect("read bound"));
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let head = String::from_utf8_lossy(raw.get(..header_end).expect("header")).to_string();
    let (method, path, content_len, create_only, has_checksum) = parse_head(&head);
    while raw.len() < header_end + content_len {
        let n = stream.read(&mut chunk).await.expect("read body");
        if n == 0 {
            break;
        }
        raw.extend_from_slice(chunk.get(..n).expect("body chunk"));
    }
    let body = raw
        .get(header_end..header_end + content_len)
        .unwrap_or_default()
        .to_vec();
    Some(ParsedRequest {
        method,
        path,
        create_only,
        has_checksum,
        body,
    })
}

fn dispatch(req: ParsedRequest, objects: &Mutex<BTreeMap<String, Vec<u8>>>) -> (u16, Vec<u8>) {
    let mut map = objects.lock().expect("map");
    match req.method.as_str() {
        "PUT" if req.has_checksum && req.path.contains("capability-probes") => {
            (400, b"BadDigest".to_vec())
        }
        "PUT" if req.create_only && map.contains_key(&req.path) => (412, Vec::new()),
        "PUT" => {
            map.insert(req.path, req.body);
            (200, Vec::new())
        }
        "GET" => map
            .get(&req.path)
            .map_or((404, Vec::new()), |b| (200, b.clone())),
        "DELETE" => {
            map.remove(&req.path);
            (204, Vec::new())
        }
        "POST" => {
            let xml = String::from_utf8_lossy(&req.body);
            let mut out = String::from("<DeleteResult>");
            for key in xml
                .split("<Key>")
                .skip(1)
                .filter_map(|s| s.split_once("</Key>"))
                .map(|(k, _)| k)
            {
                map.remove(&format!("/checkpoint-test/{key}"));
                let _written = write!(out, "<Deleted><Key>{key}</Key></Deleted>");
            }
            out.push_str("</DeleteResult>");
            (200, out.into_bytes())
        }
        _ => (405, Vec::new()),
    }
}

async fn handle_s3<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut S,
    objects: &Mutex<BTreeMap<String, Vec<u8>>>,
    pause_next: &Mutex<bool>,
    put_arrived: &Notify,
    release_put: &Notify,
) {
    let Some(req) = read_request(stream).await else {
        return;
    };
    if req.method == "PUT" && req.path.contains("/workspaces/") {
        let should_pause = std::mem::replace(&mut *pause_next.lock().expect("flag"), false);
        if should_pause {
            put_arrived.notify_one();
            release_put.notified().await;
        }
    }
    let (status, resp_body) = dispatch(req, objects);
    let reply = format!(
        "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nETag: \"e\"\r\nLast-Modified: Wed, 04 Nov 2026 00:00:00 GMT\r\nConnection: close\r\n\r\n",
        resp_body.len()
    );
    let _res = stream.write_all(reply.as_bytes()).await;
    let _res = stream.write_all(&resp_body).await;
    let _res = stream.shutdown().await;
}
