//! A loopback Atlassian, answering the two calls one Jira connect makes.
//!
//! One listener for both, because `Exchange::pointed_at` moves every host a
//! connect dials to the same origin — so the token POST and the site listing
//! arrive here and are told apart by their PATH, exactly as the real vendor
//! tells them apart. A fake per call would not be a fake of the thing under
//! test: routing by path is the property the pin has.
//!
//! It records the code it was handed, which is what lets the round trip assert
//! that the value the callback carried is the value that reached the vendor —
//! a handoff that type-checks whether or not it is right.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::sync::Mutex;

/// The access token this vendor issues.
pub(crate) const ACCESS_TOKEN: &str = "fixture-jira-access-token";

/// The refresh token beside it.
pub(crate) const REFRESH_TOKEN: &str = "fixture-jira-refresh-token";

/// The site the grant is scoped to.
pub(crate) const CLOUD_ID: &str = "fixture-cloud-id";

/// That site's URL.
pub(crate) const SITE_URL: &str = "https://fixture.atlassian.net";

/// That site's human name, which becomes the grant's label.
pub(crate) const SITE_NAME: &str = "Fixture Jira";

/// How long the issued token lasts, in seconds.
const EXPIRES_IN: i64 = 3600;

/// The path Atlassian lists a token's accessible sites on.
const SITES_PATH: &str = "/oauth/token/accessible-resources";

/// A loopback Atlassian, serving until it is dropped.
pub(crate) struct FakeAtlassian {
    /// The origin a pinned exchange dials.
    base: String,
    /// The `code` form field the token POST carried, once one arrives.
    redeemed: Arc<Mutex<Option<String>>>,
    pub(super) requests: Arc<Mutex<Vec<String>>>,
    refreshes: Arc<AtomicUsize>,
    /// The accept loop, aborted on drop.
    serving: tokio::task::JoinHandle<()>,
}

impl FakeAtlassian {
    /// Binds a loopback port and serves both calls until dropped.
    pub(crate) async fn serving() -> Self {
        Self::serving_with_token(ACCESS_TOKEN.to_owned()).await
    }

    pub(crate) async fn serving_with_token(access_token: String) -> Self {
        Self::with_refresh_replies(access_token, &[]).await
    }

    /// Scripts successive refresh responses while the initial consent exchange succeeds.
    pub(crate) async fn with_refresh_replies(
        access_token: String,
        replies: &'static [(&'static str, &'static str)],
    ) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("a loopback port is available");
        let port = listener.local_addr().expect("the listener is bound").port();
        let redeemed = Arc::new(Mutex::new(None));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let log = Arc::clone(&requests);
        let recorder = Arc::clone(&redeemed);
        let refreshes = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&refreshes);

        let serving = tokio::spawn(async move {
            while let Ok((mut socket, _peer)) = listener.accept().await {
                let received = read_http_request(&mut socket).await;

                let (status, body) = if received.contains(SITES_PATH) {
                    ("200 OK", sites())
                } else if form_field(&received, "grant_type").as_deref() == Some("refresh_token") {
                    let index = count.fetch_add(1, Ordering::Relaxed);
                    replies.get(index).map_or_else(
                        || ("200 OK", token(&access_token)),
                        |(status, body)| (*status, (*body).to_owned()),
                    )
                } else {
                    if let Some(code) = form_field(&received, "code") {
                        *recorder.lock().await = Some(code);
                    }
                    ("200 OK", token(&access_token))
                };
                log.lock().await.push(received);
                let response = format!(
                    "HTTP/1.1 {status}\r\ncontent-type: application/json\r\n\
                     content-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _written = socket.write_all(response.as_bytes()).await;
                let _flushed = socket.shutdown().await;
            }
        });

        Self {
            base: format!("http://127.0.0.1:{port}"),
            requests,
            redeemed,
            refreshes,
            serving,
        }
    }

    pub(crate) fn refreshes(&self) -> usize {
        self.refreshes.load(Ordering::Relaxed)
    }

    /// The origin every pinned call lands on.
    pub(crate) fn base(&self) -> &str {
        &self.base
    }

    /// The authorization code this vendor was handed, if it was handed one.
    pub(crate) async fn redeemed_code(&self) -> Option<String> {
        self.redeemed.lock().await.clone()
    }
}

impl Drop for FakeAtlassian {
    fn drop(&mut self) {
        self.serving.abort();
    }
}

/// The token endpoint's answer.
fn token(access_token: &str) -> String {
    format!(
        r#"{{"access_token":"{access_token}","refresh_token":"{REFRESH_TOKEN}","expires_in":{EXPIRES_IN},"token_type":"Bearer"}}"#
    )
}

/// The site listing's answer: one site, as Atlassian shapes it.
fn sites() -> String {
    format!(r#"[{{"id":"{CLOUD_ID}","name":"{SITE_NAME}","url":"{SITE_URL}"}}]"#)
}

/// Reads a complete HTTP/1.1 request (headers through `\r\n\r\n` plus any
/// declared `content-length` or `transfer-encoding: chunked` body) under a
/// bounded deadline so closing the socket never races a 1 MiB header or stalls.
async fn read_http_request(socket: &mut tokio::net::TcpStream) -> String {
    const READ_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);
    let mut bytes = Vec::with_capacity(4096);
    let _bounded =
        tokio::time::timeout(READ_DEADLINE, drain_http_request(socket, &mut bytes)).await;
    String::from_utf8_lossy(&bytes).into_owned()
}

async fn drain_http_request(socket: &mut tokio::net::TcpStream, bytes: &mut Vec<u8>) {
    const MAX_REQUEST_BYTES: usize = 4 * 1024 * 1024;
    let mut chunk = vec![0_u8; 65_536];
    let mut framing: Option<RequestFraming> = None;
    while bytes.len() < MAX_REQUEST_BYTES {
        let limit = MAX_REQUEST_BYTES
            .saturating_sub(bytes.len())
            .min(chunk.len());
        let Ok(read) = socket
            .read(chunk.get_mut(..limit).unwrap_or_default())
            .await
        else {
            break;
        };
        if read == 0 {
            break;
        }
        let scan_start = bytes.len().saturating_sub(3);
        bytes.extend_from_slice(chunk.get(..read).unwrap_or_default());
        if framing.is_none()
            && let Some(offset) = bytes
                .get(scan_start..)
                .unwrap_or_default()
                .windows(4)
                .position(|window| window == b"\r\n\r\n")
        {
            framing = Some(parse_request_framing(bytes, scan_start + offset));
        }
        if framing.is_some_and(|frame| frame.is_complete(bytes)) {
            break;
        }
    }
}

#[derive(Clone, Copy)]
enum RequestFraming {
    ContentLength(usize),
    Chunked { body_start: usize },
}

impl RequestFraming {
    fn is_complete(self, bytes: &[u8]) -> bool {
        match self {
            Self::ContentLength(total) => bytes.len() >= total,
            Self::Chunked { body_start } => {
                chunked_body_complete(bytes.get(body_start..).unwrap_or_default())
            }
        }
    }
}

fn chunked_body_complete(mut rest: &[u8]) -> bool {
    loop {
        let Some(line_end) = rest.windows(2).position(|window| window == b"\r\n") else {
            return false;
        };
        let size_line = std::str::from_utf8(rest.get(..line_end).unwrap_or_default()).unwrap_or("");
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let Ok(size) = usize::from_str_radix(size_hex, 16) else {
            return true;
        };
        let Some(after_line) = rest.get(line_end + 2..) else {
            return false;
        };
        if size == 0 {
            return after_line.starts_with(b"\r\n")
                || after_line.windows(4).any(|window| window == b"\r\n\r\n");
        }
        let Some(next) = after_line.get(size + 2..) else {
            return false;
        };
        rest = next;
    }
}

fn parse_request_framing(bytes: &[u8], header_end: usize) -> RequestFraming {
    let body_start = header_end + 4;
    let headers = String::from_utf8_lossy(bytes.get(..header_end).unwrap_or_default());
    let mut content_len = 0;
    for line in headers.lines().skip(1) {
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("transfer-encoding")
            && value.to_ascii_lowercase().contains("chunked")
        {
            return RequestFraming::Chunked { body_start };
        }
        if name.eq_ignore_ascii_case("content-length")
            && let Ok(parsed) = value.trim().parse::<usize>()
        {
            content_len = parsed;
        }
    }
    RequestFraming::ContentLength(body_start.saturating_add(content_len))
}

/// One `application/x-www-form-urlencoded` field out of a request.
pub(super) fn form_field(request: &str, name: &str) -> Option<String> {
    let body = request.split("\r\n\r\n").nth(1)?;
    body.split('&')
        .filter_map(|pair| pair.split_once('='))
        .find(|(key, _value)| *key == name)
        .map(|(_key, value)| value.replace('+', " "))
}
