//! Minimal in-process S3/R2 HTTP test double for multipart route tests.

use base64::{Engine as _, prelude::BASE64_STANDARD};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Mutex;

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

struct BucketRequest {
    method: String,
    path: String,
    query: String,
    range: Option<(usize, usize)>,
    create_only: bool,
    checksum: Option<String>,
    body: Vec<u8>,
}

struct ParsedHeaders {
    method: String,
    path: String,
    query: String,
    range: Option<(usize, usize)>,
    len: usize,
    create_only: bool,
    checksum: Option<String>,
}

fn parse_bucket_headers(head: &str) -> ParsedHeaders {
    let mut lines = head.lines();
    let mut first = lines.next().unwrap_or_default().split_whitespace();
    let method = first.next().unwrap_or_default().to_owned();
    let target = first.next().unwrap_or_default();
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut range = None;
    let (mut len, mut create_only, mut checksum) = (0_usize, false, None);
    for (k, v) in lines.filter_map(|l| l.split_once(':')) {
        if k.eq_ignore_ascii_case("range") {
            let (start, end) = v
                .trim()
                .strip_prefix("bytes=")
                .expect("test range")
                .split_once('-')
                .expect("test range");
            range = Some((
                start.parse().expect("test range"),
                end.parse().expect("test range"),
            ));
        } else if k.eq_ignore_ascii_case("content-length") {
            len = v.trim().parse().unwrap_or(0);
        } else if k.eq_ignore_ascii_case("if-none-match") && v.trim() == "*" {
            create_only = true;
        } else if k.eq_ignore_ascii_case("x-amz-checksum-sha256") {
            checksum = Some(v.trim().to_owned());
        }
    }
    ParsedHeaders {
        method,
        path: path.to_owned(),
        query: query.to_owned(),
        range,
        len,
        create_only,
        checksum,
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
        query: parsed.query,
        range: parsed.range,
        create_only: parsed.create_only,
        checksum: parsed.checksum,
        body,
    })
}

fn dispatch_bucket_request(
    req: BucketRequest,
    objects: &Mutex<BTreeMap<String, Vec<u8>>>,
) -> (u16, Vec<u8>) {
    if req.query.starts_with("uploads") {
        let id = super::mint();
        objects
            .lock()
            .expect("bucket")
            .insert(format!("{}?{id}", req.path), Vec::new());
        return (200,format!("<InitiateMultipartUploadResult><UploadId>{id}</UploadId></InitiateMultipartUploadResult>").into_bytes());
    }
    let value = |key: &str| req.query.split('&').find_map(|s| s.strip_prefix(key));
    if let Some(id) = value("uploadId=") {
        let prefix = format!("{}?{id}", req.path);
        let mut map = objects.lock().expect("bucket");
        if !map.contains_key(&prefix) {
            return (404, Vec::new());
        }
        if let Some(part) = value("partNumber=") {
            map.insert(format!("{prefix}/{part}"), req.body);
            return (200, Vec::new());
        }
        if req.method == "DELETE" {
            map.retain(|k, _| !k.starts_with(&prefix));
            return (204, Vec::new());
        }
        let mut data = map.remove(&prefix).expect("session");
        let count = String::from_utf8_lossy(&req.body)
            .matches("<PartNumber>")
            .count();
        for index in 1..=count {
            let part = map
                .remove(&format!("{prefix}/{index}"))
                .expect("missing part");
            if index < count {
                assert!(part.len() >= 5 * 1024 * 1024);
            }
            data.extend_from_slice(&part);
        }
        map.insert(req.path, data);
        return (
            200,
            b"<CompleteMultipartUploadResult><ETag>done</ETag></CompleteMultipartUploadResult>"
                .to_vec(),
        );
    }
    match req.method.as_str() {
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
    pub(super) pause_create: bool,
    pub(super) started: tokio::sync::Notify,
    pub(super) resume: tokio::sync::Notify,
    pub(super) reads: std::sync::atomic::AtomicUsize,
    pub(super) checksum_reply: Mutex<Option<&'static str>>,
    pub(super) refuse: Mutex<Option<http::Method>>,
}

pub(super) async fn serve_bucket_conn<S: tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin>(
    stream: &mut S,
    objects: &Mutex<BTreeMap<String, Vec<u8>>>,
    pause: Option<&PutPause>,
) {
    let Some(req) = read_bucket_request(stream).await else {
        return;
    };
    let refused = req.path.contains("/objects/")
        && pause.is_some_and(|p| {
            p.refuse
                .lock()
                .expect("refusal")
                .as_ref()
                .is_some_and(|method| method == req.method.as_str())
        });
    if req.path.contains("/objects/")
        && let Some(pause) = pause
    {
        // Refused writes fail immediately without blocking object-store retries on `resume`.
        let should_pause = !refused
            && if pause.pause_create {
                req.query.starts_with("uploads")
            } else {
                req.method == "PUT"
            };
        if should_pause {
            pause.started.notify_one();
            pause.resume.notified().await;
        } else if req.method == "GET" {
            pause
                .reads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
    }
    let range = req.range;
    let mut checksum = String::new();
    let (mut status, mut out) = if refused {
        (503, Vec::new())
    } else if req.method == "PUT"
        && let Some(expected) = &req.checksum
    {
        let actual = BASE64_STANDARD.encode(af_crypto::digest::sha256(&req.body));
        if &actual == expected && req.create_only {
            checksum = pause
                .and_then(|p| *p.checksum_reply.lock().expect("reply"))
                .map_or_else(
                    || format!("x-amz-checksum-sha256: {actual}\r\n"),
                    str::to_owned,
                );
            dispatch_bucket_request(req, objects)
        } else {
            (400, Vec::new())
        }
    } else {
        dispatch_bucket_request(req, objects)
    };
    let mut content_range = String::new();
    if let Some((start, end)) = range
        && status == 200
    {
        content_range = format!("Content-Range: bytes {start}-{end}/{}\r\n", out.len());
        out = out[start..=end].to_vec();
        status = 206;
    }
    let reply = format!(
        "HTTP/1.1 {status} OK\r\n{content_range}{checksum}Content-Length: {}\r\nETag: \"e\"\r\nConnection: close\r\n\r\n",
        out.len()
    );
    let _res = stream.write_all(reply.as_bytes()).await;
    if !out.is_empty() {
        let _res = stream.write_all(&out).await;
    }
    let _res = stream.shutdown().await;
}
