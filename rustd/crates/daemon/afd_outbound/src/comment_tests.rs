use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use afd_app::Provider;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

use super::{
    CommentPoster, CommentProtocol, Deliver as _, Outgoing, PageScan, TokenLookup, TokenSource,
    Verdict,
};
use crate::token::OutboundAuth;

#[derive(Debug)]
struct StubTokens(bool);

impl TokenSource for StubTokens {
    fn resolve(
        &self,
        _: &Uuid7,
        _: Option<&Uuid7>,
        _: Provider,
    ) -> impl Future<Output = TokenLookup> + Send {
        std::future::ready(if self.0 {
            TokenLookup::Retryable("temp")
        } else {
            TokenLookup::Ready(OutboundAuth {
                token: SecretString::new("tok".into()),
                cloud_id: None,
                org_id: None,
                api_base: None,
            })
        })
    }
}

#[derive(Debug, Clone)]
struct StubProto {
    fail_check_build: bool,
    fail_post_build: bool,
    post_url: String,
}

impl CommentProtocol for StubProto {
    const PROVIDER: Provider = Provider::GitHub;
    type Destination = String;
    type Page = usize;

    fn validate_destination(dest: &Self::Destination) -> bool {
        !dest.is_empty()
    }

    fn build_check_page(
        &self,
        http: &reqwest::Client,
        _: &String,
        _: &OutboundAuth,
        _: &usize,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        if self.fail_check_build {
            Err("bad_check")
        } else {
            Ok(http.get(&self.post_url))
        }
    }

    fn scan_check_page(
        &self,
        _: Option<&serde_json::Value>,
        _: &Uuid7,
        page: &usize,
    ) -> PageScan<usize> {
        PageScan::Next(page + 1)
    }

    fn build_post(
        &self,
        http: &reqwest::Client,
        _: &String,
        _: &OutboundAuth,
        _: &str,
    ) -> Result<reqwest::RequestBuilder, &'static str> {
        if self.fail_post_build {
            Err("bad_post")
        } else {
            Ok(http.post(&self.post_url))
        }
    }

    fn check_post_body(body: &str) -> Option<(&'static str, Verdict)> {
        body.contains("err")
            .then_some(("body_err", Verdict::Permanent))
    }
}

async fn serve_http() -> Option<(std::net::SocketAddr, tokio::task::JoinHandle<()>)> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.ok()?;
    let addr = listener.local_addr().ok()?;
    let task = tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = [0_u8; 512];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let body = if buf.get(..4) == Some(b"POST") {
                "err"
            } else {
                "[]"
            };
            let reply = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = n;
            drop(stream.write_all(reply.as_bytes()).await);
        }
    });
    Some((addr, task))
}

#[tokio::test]
async fn comment_poster_handles_retryable_tokens_endless_history_and_post_errors() {
    let Some((addr, server)) = serve_http().await else {
        return;
    };
    #[expect(clippy::disallowed_methods, reason = "loopback test HTTP client")]
    let Ok(http) = reqwest::Client::builder().no_proxy().build() else {
        return;
    };
    let Ok(id) = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f") else {
        return;
    };
    let job = Outgoing {
        fleet_id: id.clone(),
        tenant_id: id.clone(),
        workspace_id: id.clone(),
        turn_id: id,
        provider: "github".into(),
        destination: "\"a\"".into(),
        answer: "hi".into(),
    };
    let url = format!("http://{addr}/ok");
    // History that never ends is read until the deadline, then tried again.
    let mk = |fc, fp, u: &str, r| CommentPoster {
        check_deadline: Duration::from_millis(50),
        ..CommentPoster::with_protocol(
            StubProto {
                fail_check_build: fc,
                fail_post_build: fp,
                post_url: u.to_owned(),
            },
            StubTokens(r),
            http.clone(),
        )
    };
    assert_eq!(
        mk(false, false, &url, true).deliver(&job).await,
        Verdict::Retryable
    );
    assert_eq!(
        mk(false, false, &url, false).redeliver(&job).await,
        Verdict::Retryable
    );
    assert_eq!(
        mk(false, false, &url, false).deliver(&job).await,
        Verdict::Permanent
    );
    assert_eq!(
        mk(true, true, "http://127.0.0.1:1", false)
            .redeliver(&job)
            .await,
        Verdict::Permanent
    );
    assert_eq!(
        mk(true, true, "http://127.0.0.1:1", false)
            .deliver(&job)
            .await,
        Verdict::Permanent
    );
    assert_eq!(
        mk(false, false, "http://127.0.0.1:1", false)
            .deliver(&job)
            .await,
        Verdict::Retryable
    );
    server.abort();
}
