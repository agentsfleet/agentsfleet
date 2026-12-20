#![expect(
    clippy::expect_used,
    reason = "unit tests assert preconditions by panicking loudly"
)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_crypto::secret::SecretString;
use af_wire::notify::NotifyPriority;
use axum::Router;
use axum::body::Bytes;
use axum::http::StatusCode;
use axum::routing::post;
use reqwest::{Client, Url};
use tokio::net::TcpListener;

use super::{
    MAX_DETAIL_BYTES, MAX_REPLY_BYTES, NotifyFailure, OutboundNotification, Pushover, Vendor,
    masked_error_detail, priority_value,
};

struct FailingSerialize;
impl serde::Serialize for FailingSerialize {
    fn serialize<S: serde::Serializer>(&self, _: S) -> Result<S::Ok, S::Error> {
        Err(serde::ser::Error::custom("cannot serialize"))
    }
}

struct FakeReply {
    status: StatusCode,
    body: Vec<u8>,
}

async fn spawn_fake(
    reply: FakeReply,
) -> (
    Url,
    Url,
    Arc<Mutex<Vec<String>>>,
    tokio::task::JoinHandle<()>,
) {
    let recorded = Arc::new(Mutex::new(Vec::<String>::new()));
    let status = reply.status;
    let body = Bytes::from(reply.body);

    let seen = Arc::clone(&recorded);
    let app = Router::new().fallback(post(move |payload: String| {
        let seen = Arc::clone(&seen);
        let out = body.clone();
        async move {
            seen.lock().expect("seen lock").push(payload);
            (status, out)
        }
    }));

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let addr = listener.local_addr().expect("addr");
    let handle = tokio::spawn(async move {
        let _served = axum::serve(listener, app).await;
    });
    let messages_url = Url::parse(&format!("http://{addr}/messages.json")).expect("url");
    let validate_url = Url::parse(&format!("http://{addr}/users/validate.json")).expect("url");
    (messages_url, validate_url, recorded, handle)
}

fn client_for(messages_url: Url, validate_url: Url) -> Pushover {
    #[expect(
        clippy::disallowed_methods,
        reason = "unit tests target a loopback fake Pushover server without the egress guard"
    )]
    let client = Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .expect("test client");
    Pushover {
        client,
        messages_url,
        validate_url,
    }
}

fn secret(value: &str) -> SecretString {
    SecretString::new(value.to_owned())
}

#[test]
fn priority_maps_to_pushover_integers() {
    assert_eq!(priority_value(NotifyPriority::Low), Some(-1));
    assert_eq!(priority_value(NotifyPriority::Normal), None);
    assert_eq!(priority_value(NotifyPriority::High), Some(1));
}

#[test]
fn pushover_new_builds_production_client() {
    let client = Pushover::new().expect("production client builds");
    assert_eq!(client.messages_url.as_str(), super::MESSAGES_URL);
    assert_eq!(client.validate_url.as_str(), super::VALIDATE_URL);
}

#[test]
fn masked_error_detail_scrubs_fallbacks_and_caps_length() {
    let token = secret("demo-app-tok");
    let user = secret("demo-usr-key");

    let json_body = br#"{"status":0,"errors":["invalid token demo-app-tok for demo-usr-key"]}"#;
    let detail = masked_error_detail(json_body, &token, &user);
    assert!(!detail.contains("demo-app-tok"), "{detail}");
    assert!(!detail.contains("demo-usr-key"), "{detail}");
    assert!(detail.contains("[masked]"), "{detail}");

    let plain_body = b"  plain text refusal for demo-usr-key  ";
    let plain = masked_error_detail(plain_body, &token, &user);
    assert_eq!(plain, "plain text refusal for [masked]");

    let empty = masked_error_detail(b"   ", &token, &user);
    assert_eq!(empty, "request refused by Pushover");

    let long_body = "x".repeat(MAX_DETAIL_BYTES + 80);
    let capped = masked_error_detail(long_body.as_bytes(), &token, &user);
    assert_eq!(capped.len(), MAX_DETAIL_BYTES);
}

#[tokio::test]
async fn send_handles_ok_empty_creds_oversized_and_429() {
    let tok = secret("demo-app-tok");
    let usr = secret("demo-usr-key");
    let empty = secret("");
    let timeout = Duration::from_secs(5);

    let (msg_url, val_url, seen, server) = spawn_fake(FakeReply {
        status: StatusCode::OK,
        body: vec![b'a'; MAX_REPLY_BYTES + 2048],
    })
    .await;
    let vendor = client_for(msg_url, val_url);
    let note = |message, title, priority| OutboundNotification {
        message,
        title,
        priority,
    };
    assert_eq!(
        vendor
            .send(
                &empty,
                &usr,
                note("hi", None, NotifyPriority::Normal),
                timeout
            )
            .await,
        Err(NotifyFailure::InvalidCredential)
    );
    vendor
        .send(
            &tok,
            &usr,
            note("deploy complete", Some("ops"), NotifyPriority::High),
            timeout,
        )
        .await
        .expect("200 OK succeeds");
    let sent = seen.lock().expect("seen").clone();
    assert_eq!(sent.len(), 1);
    let first = sent.first().expect("one recorded request");
    assert!(first.contains("\"priority\":1"), "{first}");
    assert!(first.contains("\"title\":\"ops\""), "{first}");
    server.abort();

    let (msg_url, val_url, _, server) = spawn_fake(FakeReply {
        status: StatusCode::TOO_MANY_REQUESTS,
        body: br#"{"status":0,"errors":["application limit reached"]}"#.to_vec(),
    })
    .await;
    assert_eq!(
        client_for(msg_url, val_url)
            .send(&tok, &usr, note("hi", None, NotifyPriority::Low), timeout)
            .await,
        Err(NotifyFailure::AllowanceExhausted)
    );
    server.abort();
}

#[tokio::test]
async fn send_handles_4xx_5xx_and_unreachable() {
    let tok = secret("demo-app-tok");
    let usr = secret("demo-usr-key");
    let timeout = Duration::from_secs(5);
    let note = OutboundNotification {
        message: "hi",
        title: None,
        priority: NotifyPriority::Normal,
    };

    let (msg_url, val_url, _, server) = spawn_fake(FakeReply {
        status: StatusCode::BAD_REQUEST,
        body: br#"{"status":0,"errors":["bad user demo-usr-key"]}"#.to_vec(),
    })
    .await;
    let err = client_for(msg_url, val_url)
        .send(&tok, &usr, note, timeout)
        .await
        .expect_err("400 refused");
    assert_eq!(
        err,
        NotifyFailure::VendorRefused {
            status: 400,
            detail: "bad user [masked]".to_owned(),
        }
    );
    server.abort();

    let (msg_url, val_url, _, server) = spawn_fake(FakeReply {
        status: StatusCode::INTERNAL_SERVER_ERROR,
        body: b"upstream down".to_vec(),
    })
    .await;
    assert_eq!(
        client_for(msg_url, val_url)
            .send(&tok, &usr, note, timeout)
            .await,
        Err(NotifyFailure::DeadlineExceeded)
    );
    server.abort();

    // Truncated HTTP body (EOF before Content-Length) hits the stream-error branch.
    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let trunc_addr = listener.local_addr().expect("addr");
    let trunc_server = tokio::spawn(async move {
        use tokio::io::AsyncWriteExt as _;
        if let Ok((mut stream, _)) = listener.accept().await {
            let _written = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\nConnection: close\r\n\r\nhi")
                .await;
        }
    });
    let trunc_url = Url::parse(&format!("http://{trunc_addr}/messages.json")).expect("url");
    assert_eq!(
        client_for(trunc_url.clone(), trunc_url)
            .send(&tok, &usr, note, timeout)
            .await,
        Err(NotifyFailure::DeadlineExceeded)
    );
    let _joined = trunc_server.await;
    assert_eq!(
        super::encode_json(&FailingSerialize),
        Err(NotifyFailure::DeadlineExceeded)
    );

    let closed = Url::parse("http://127.0.0.1:9/messages.json").expect("url");
    assert_eq!(
        client_for(closed.clone(), closed)
            .send(&tok, &usr, note, Duration::from_millis(200))
            .await,
        Err(NotifyFailure::DeadlineExceeded)
    );
}

#[tokio::test]
async fn validate_user_handles_valid_invalid_4xx_5xx_malformed_and_unreachable() {
    let tok = secret("demo-app-tok");
    let usr = secret("demo-usr-key");
    let empty = secret("");
    let timeout = Duration::from_secs(5);

    let (msg_url, val_url, _, server) = spawn_fake(FakeReply {
        status: StatusCode::OK,
        body: br#"{"status":1}"#.to_vec(),
    })
    .await;
    let vendor = client_for(msg_url, val_url);
    assert_eq!(
        vendor.validate_user(&tok, &empty, timeout).await,
        Err(NotifyFailure::InvalidCredential)
    );
    assert_eq!(vendor.validate_user(&tok, &usr, timeout).await, Ok(true));
    server.abort();

    let (msg_url, val_url, _, server) = spawn_fake(FakeReply {
        status: StatusCode::OK,
        body: br#"{"status":0}"#.to_vec(),
    })
    .await;
    assert_eq!(
        client_for(msg_url, val_url)
            .validate_user(&tok, &usr, timeout)
            .await,
        Ok(false)
    );
    server.abort();

    let (msg_url, val_url, _, server) = spawn_fake(FakeReply {
        status: StatusCode::OK,
        body: b"not-json".to_vec(),
    })
    .await;
    assert_eq!(
        client_for(msg_url, val_url)
            .validate_user(&tok, &usr, timeout)
            .await,
        Err(NotifyFailure::DeadlineExceeded)
    );
    server.abort();

    let (msg_url, val_url, _, server) = spawn_fake(FakeReply {
        status: StatusCode::BAD_REQUEST,
        body: br#"{"status":0,"errors":["user identifier is not a valid user"]}"#.to_vec(),
    })
    .await;
    assert_eq!(
        client_for(msg_url, val_url)
            .validate_user(&tok, &usr, timeout)
            .await,
        Ok(false)
    );
    server.abort();

    let (msg_url, val_url, _, server) = spawn_fake(FakeReply {
        status: StatusCode::TOO_MANY_REQUESTS,
        body: b"{}".to_vec(),
    })
    .await;
    assert_eq!(
        client_for(msg_url, val_url)
            .validate_user(&tok, &usr, timeout)
            .await,
        Err(NotifyFailure::AllowanceExhausted)
    );
    server.abort();

    let longer_usr = secret("demo-user-key-much-longer");
    let detail = masked_error_detail(
        b"bad demo-user-key-much-longer and demo-app-tok",
        &tok,
        &longer_usr,
    );
    assert!(!detail.contains("demo-user-key-much-longer") && !detail.contains("demo-app-tok"));
    assert_eq!(
        masked_error_detail(b"plain", &secret(""), &secret("")),
        "plain"
    );

    let (msg_url, val_url, _, server) = spawn_fake(FakeReply {
        status: StatusCode::BAD_GATEWAY,
        body: b"bad gateway".to_vec(),
    })
    .await;
    assert_eq!(
        client_for(msg_url, val_url)
            .validate_user(&tok, &usr, timeout)
            .await,
        Err(NotifyFailure::DeadlineExceeded)
    );
    server.abort();

    let closed = Url::parse("http://127.0.0.1:9/users/validate.json").expect("url");
    assert_eq!(
        client_for(closed.clone(), closed)
            .validate_user(&tok, &usr, Duration::from_millis(200))
            .await,
        Err(NotifyFailure::DeadlineExceeded)
    );
}
