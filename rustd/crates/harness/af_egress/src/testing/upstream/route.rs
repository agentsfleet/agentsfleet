//! Responses and captured requests for the routed HTTPS boundary.
#![expect(
    clippy::expect_used,
    reason = "test support: invalid scripted responses must fail loudly"
)]

use hyper::header::HeaderMap;
use hyper::{Method, StatusCode};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const JSON: &str = "application/json";

/// One answer to one request.
#[derive(Debug, Clone)]
pub struct Reply {
    pub(super) status: StatusCode,
    pub(super) location: Option<String>,
    pub(super) body: String,
    /// Stream the body, then fail the stream, so the connection closes
    /// mid-read after the declared length promised more.
    pub(super) cut: bool,
    pub(super) content_type: &'static str,
}

impl Reply {
    /// `body`, answered with `status` as JSON.
    ///
    /// # Panics
    /// `status` is not an HTTP status.
    #[must_use]
    pub fn json(status: u16, body: &serde_json::Value) -> Self {
        Self {
            status: StatusCode::from_u16(status).expect("a scripted status is valid"),
            location: None,
            body: body.to_string(),
            cut: false,
            content_type: JSON,
        }
    }

    /// A redirect to `location`, as GitHub answers a job's log.
    ///
    /// # Panics
    /// `status` is not an HTTP status.
    #[must_use]
    pub fn redirect(status: u16, location: &str) -> Self {
        Self {
            status: StatusCode::from_u16(status).expect("a scripted status is valid"),
            location: Some(location.to_owned()),
            body: String::new(),
            cut: false,
            content_type: JSON,
        }
    }

    /// A 200 whose body stops short of the length it declares: TLS completes,
    /// the headers arrive, and the read fails partway.
    #[must_use]
    pub fn cut(body: &str) -> Self {
        Self {
            status: StatusCode::OK,
            location: None,
            body: body.to_owned(),
            cut: true,
            content_type: JSON,
        }
    }

    /// Downloaded job text or an upstream error, without a JSON wrapper.
    ///
    /// # Panics
    /// `status` is not an HTTP status.
    #[must_use]
    pub fn text(status: u16, body: &str) -> Self {
        Self {
            status: StatusCode::from_u16(status).expect("a scripted status is valid"),
            location: None,
            body: body.to_owned(),
            cut: false,
            content_type: "text/plain",
        }
    }
}

/// What one host answers at one method and path.
#[derive(Debug)]
pub struct Route {
    pub(super) host: &'static str,
    pub(super) method: Method,
    /// The path this route answers.
    pub path: String,
    source: ReplySource,
}

/// A route that computes its reply from the request it answers.
pub type Handler = Arc<dyn Fn(&Seen) -> Reply + Send + Sync>;
enum ReplySource {
    Sequence {
        replies: Vec<Reply>,
        next: AtomicUsize,
    },
    Stateful(Handler),
}
impl std::fmt::Debug for ReplySource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Sequence { .. } => "Sequence",
            Self::Stateful(_) => "Stateful",
        })
    }
}

impl Route {
    /// `method` `path` at `host`, answered by `replies` in order.
    #[must_use]
    pub fn new(host: &'static str, method: Method, path: &str, replies: Vec<Reply>) -> Self {
        Self {
            host,
            method,
            path: path.to_owned(),
            source: ReplySource::Sequence {
                replies,
                next: AtomicUsize::new(0),
            },
        }
    }

    /// Commits fixture-owned remote state before a response reaches the wire.
    #[must_use]
    pub fn stateful(host: &'static str, method: Method, path: &str, handler: Handler) -> Self {
        Self {
            host,
            method,
            path: path.to_owned(),
            source: ReplySource::Stateful(handler),
        }
    }

    /// The next reply, the last one repeating.
    pub(super) fn reply(&self, request: &Seen) -> Option<Reply> {
        match &self.source {
            ReplySource::Sequence { replies, next } => {
                let index = next.fetch_add(1, Ordering::Relaxed);
                replies.get(index).or_else(|| replies.last()).cloned()
            }
            ReplySource::Stateful(handler) => Some(handler(request)),
        }
    }
}

/// One request the fake saw.
#[derive(Debug)]
pub struct Seen {
    /// The host the request named, without its port.
    pub host: String,
    /// Its method.
    pub method: Method,
    /// Its path.
    pub path: String,
    /// The query, empty when the request carried none.
    pub query: String,
    /// Its headers, credentials included.
    pub headers: HeaderMap,
    /// Its body, read lossily as UTF-8.
    pub body: String,
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use reqwest::Method;

    use super::{Reply, Route};

    #[test]
    fn route_debug_names_both_reply_sources() {
        let sequence = Route::new(
            "api.example",
            Method::GET,
            "/a",
            vec![Reply::text(200, "ok")],
        );
        let stateful = Route::stateful(
            "api.example",
            Method::POST,
            "/b",
            Arc::new(|_| Reply::text(200, "ok")),
        );
        assert!(format!("{sequence:?}").contains("Sequence"));
        assert!(format!("{stateful:?}").contains("Stateful"));
    }
}
