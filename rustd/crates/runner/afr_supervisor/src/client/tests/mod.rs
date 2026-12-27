//! A shared daemon seam, with routing, retry and real transport behavior separate.
#![expect(clippy::unwrap_used, reason = "test fixtures must fail loudly")]

mod durable_task;
mod retry;
mod routing;
mod transport;
mod web;

use super::{Call, HttpRunnerApi, RunnerApi, Verb};
use crate::config::{Config, ENV_API_URL, ENV_RUNNER_TOKEN};
use axum::body::Bytes as AxumBytes;
use axum::http::{HeaderMap, Method, StatusCode, Uri};
use bytes::Bytes;
use tokio::sync::mpsc;

/// What the test daemon saw of one request.
#[derive(Debug)]
struct Seen {
    method: Method,
    path: String,
    authorization: Option<String>,
    content_type: Option<String>,
    body: AxumBytes,
}

/// A daemon that answers `/status/{code}` with that status and an error body,
/// and everything else with 200 and the body it was sent.
async fn daemon() -> (String, mpsc::UnboundedReceiver<Seen>) {
    let (seen, received) = mpsc::unbounded_channel();
    let app = axum::Router::new().fallback(
        move |method: Method, uri: Uri, headers: HeaderMap, body: AxumBytes| {
            let seen = seen.clone();
            async move {
                let header = |name| {
                    headers
                        .get(name)
                        .map(|value: &http::HeaderValue| value.to_str().unwrap().to_owned())
                };
                let path = uri.path().to_owned();
                let (status, retry_after) =
                    path.strip_prefix("/status/")
                        .map_or((StatusCode::OK, None), |rest| {
                            rest.split_once("-after-").map_or_else(
                                || (StatusCode::from_u16(rest.parse().unwrap()).unwrap(), None),
                                |(code, after)| {
                                    (
                                        StatusCode::from_u16(code.parse().unwrap()).unwrap(),
                                        Some(after.to_owned()),
                                    )
                                },
                            )
                        });
                let reply = match status {
                    ok if ok.is_success() => body.clone(),
                    StatusCode::SERVICE_UNAVAILABLE => {
                        AxumBytes::from_static(br#"{"error_code":"UZ-DT-009"}"#)
                    }
                    StatusCode::BAD_GATEWAY => AxumBytes::from_static(b"<html>Bad gateway</html>"),
                    _ => AxumBytes::from_static(br#"{"error_code":"UZ-RUN-011"}"#),
                };
                seen.send(Seen {
                    method,
                    path,
                    authorization: header("authorization"),
                    content_type: header("content-type"),
                    body,
                })
                .unwrap();
                let mut reply_headers = HeaderMap::new();
                if let Some(after) = retry_after {
                    reply_headers.insert(
                        http::header::RETRY_AFTER,
                        http::HeaderValue::from_str(&after).unwrap(),
                    );
                }
                (status, reply_headers, reply)
            }
        },
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (format!("http://{address}/"), received)
}

fn api(base: &str, token: &str) -> crate::Result<HttpRunnerApi> {
    let env = af_core::env::MapEnv::from_pairs([
        (ENV_API_URL, base),
        (ENV_RUNNER_TOKEN, token),
        (crate::config::ENV_STREAM_URL, "https://localhost:4443"),
    ]);
    HttpRunnerApi::new(&Config::from_env(&env)?)
}

fn call(verb: Verb, path: &str, body: Option<&'static [u8]>) -> Call {
    Call {
        verb,
        path: path.to_owned().into(),
        body: body.map(Bytes::from_static),
    }
}

/// A reply body is held in a zeroing buffer: reverting the field to a plain
/// `Bytes` stops this compiling.
#[test]
fn test_reply_body_is_a_zeroing_buffer() {
    fn bytes_of(body: &super::Body) -> &zeroize::Zeroizing<Vec<u8>> {
        &body.bytes
    }
    let body = super::Body {
        verb: Verb::Heartbeat,
        created: false,
        bytes: zeroize::Zeroizing::new(b"{}".to_vec()),
    };
    assert_eq!(bytes_of(&body).as_slice(), b"{}");
}
