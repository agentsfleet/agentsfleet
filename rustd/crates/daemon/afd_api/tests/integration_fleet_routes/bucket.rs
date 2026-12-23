//! Minimal in-process S3/R2 HTTP test double for multipart route tests.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Mutex;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

struct BucketRequest {
    method: String,
    path: String,
    create_only: bool,
    has_checksum: bool,
    body: Vec<u8>,
}

struct ParsedHeaders {
    method: String,
    path: String,
    len: usize,
    create_only: bool,
    has_checksum: bool,
}

fn parse_bucket_headers(head: &str) -> ParsedHeaders {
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
    let (mut len, mut create_only, mut has_checksum) = (0_usize, false, false);
    for (k, v) in lines.filter_map(|l| l.split_once(':')) {
        if k.eq_ignore_ascii_case("content-length") {
            len = v.trim().parse().unwrap_or(0);
        } else if k.eq_ignore_ascii_case("if-none-match") && v.trim() == "*" {
            create_only = true;
        } else if k.eq_ignore_ascii_case("x-amz-checksum-sha256") {
            has_checksum = true;
        }
    }
    ParsedHeaders {
        method,
        path,
        len,
        create_only,
        has_checksum,
    }
}

async fn read_bucket_request<S: tokio::io::AsyncRead + Unpin>(
    stream: &mut S,
) -> Option<BucketRequest> {
    let (mut raw, mut buf) = (Vec::new(), [0_u8; 4096]);
    let end = loop {
        let n = stream.read(&mut buf).await.ok()?;
        if n == 0 {
            return None;
        }
        raw.extend_from_slice(&buf[..n]);
        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos + 4;
        }
    };
    let parsed = parse_bucket_headers(&String::from_utf8_lossy(&raw[..end]));
    while raw.len() < end + parsed.len {
        let Ok(n) = stream.read(&mut buf).await else {
            break;
        };
        if n == 0 {
            break;
        }
        raw.extend_from_slice(&buf[..n]);
    }
    let body = raw.get(end..end + parsed.len).unwrap_or_default().to_vec();
    Some(BucketRequest {
        method: parsed.method,
        path: parsed.path,
        create_only: parsed.create_only,
        has_checksum: parsed.has_checksum,
        body,
    })
}

fn dispatch_bucket_request(
    req: BucketRequest,
    objects: &Mutex<BTreeMap<String, Vec<u8>>>,
) -> (u16, Vec<u8>) {
    match req.method.as_str() {
        "PUT" if req.has_checksum => (400, Vec::new()),
        "PUT" => {
            let mut map = objects.lock().expect("map");
            if req.create_only && map.contains_key(&req.path) {
                (412, Vec::new())
            } else {
                map.insert(req.path, req.body);
                (200, Vec::new())
            }
        }
        "GET" => objects
            .lock()
            .expect("map")
            .get(&req.path)
            .cloned()
            .map_or((404, Vec::new()), |b| (200, b)),
        "DELETE" => {
            objects.lock().expect("map").remove(&req.path);
            (204, Vec::new())
        }
        "POST" => {
            let text = String::from_utf8_lossy(&req.body);
            let mut map = objects.lock().expect("map");
            let mut xml =
                String::from("<DeleteResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\">");
            for chunk in text.split("<Key>").skip(1) {
                if let Some((key, _)) = chunk.split_once("</Key>") {
                    map.remove(&format!("/route-test/{key}"));
                    let _res = write!(xml, "<Deleted><Key>{key}</Key></Deleted>");
                }
            }
            xml.push_str("</DeleteResult>");
            (200, xml.into_bytes())
        }
        _ => (200, Vec::new()),
    }
}

#[derive(Default)]
pub(super) struct PutPause {
    pub(super) started: tokio::sync::Notify,
    pub(super) resume: tokio::sync::Notify,
}

pub(super) async fn serve_bucket_conn<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut S,
    objects: &Mutex<BTreeMap<String, Vec<u8>>>,
    pause: Option<&PutPause>,
) {
    let Some(req) = read_bucket_request(stream).await else {
        return;
    };
    if req.method == "PUT"
        && req.path.contains("/objects/")
        && let Some(pause) = pause
    {
        pause.started.notify_one();
        pause.resume.notified().await;
    }
    let (status, out) = dispatch_bucket_request(req, objects);
    let reply = format!(
        "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nETag: \"e\"\r\nConnection: close\r\n\r\n",
        out.len()
    );
    let _res = stream.write_all(reply.as_bytes()).await;
    if !out.is_empty() {
        let _res = stream.write_all(&out).await;
    }
    let _res = stream.shutdown().await;
}
