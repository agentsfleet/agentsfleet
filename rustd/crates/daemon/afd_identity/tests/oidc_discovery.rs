//! `OpenID` Connect discovery and `/userinfo` verified-email resolution tests.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::time::Duration;

use afd_auth::principal::Subject;
use afd_auth::verifier::{VerifiedProfile, VerifyError};
use afd_identity::{ClaimUnavailable, Transport, UserInfoClient, discover};
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

const TIMEOUT: Duration = Duration::from_secs(5);

async fn serve_http(status: u16, body: Vec<u8>) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback listener");
    let addr = listener.local_addr().expect("bound addr");
    let handle = tokio::spawn(async move {
        let Ok((mut socket, _)) = listener.accept().await else {
            return;
        };
        let mut req = Vec::with_capacity(1024);
        let mut byte = [0_u8; 1];
        while socket.read_exact(&mut byte).await.is_ok() {
            req.push(byte[0]);
            if req.ends_with(b"\r\n\r\n") {
                break;
            }
        }
        let head = format!(
            "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        drop(socket.write_all(head.as_bytes()).await);
        drop(socket.write_all(&body).await);
        drop(socket.shutdown().await);
    });
    (format!("http://{addr}"), handle)
}

#[tokio::test]
async fn oidc_discovery_reads_jwks_and_userinfo_and_rejects_broken_documents() {
    let body = serde_json::json!({
        "issuer": "http://127.0.0.1:7009/auth/v1",
        "jwks_uri": "http://127.0.0.1:7009/auth/v1/oidc/certs",
        "userinfo_endpoint": "http://127.0.0.1:7009/auth/v1/oidc/userinfo",
    })
    .to_string()
    .into_bytes();
    let (base, handle) = serve_http(200, body).await;
    let doc = discover(&base, TIMEOUT, &Transport::Direct)
        .await
        .expect("discovery parses");
    handle.await.expect("server completes");
    assert_eq!(&*doc.issuer, "http://127.0.0.1:7009/auth/v1");
    assert_eq!(&*doc.jwks_uri, "http://127.0.0.1:7009/auth/v1/oidc/certs");
    assert_eq!(
        doc.userinfo_endpoint.as_deref(),
        Some("http://127.0.0.1:7009/auth/v1/oidc/userinfo")
    );

    assert_eq!(
        discover("   ", TIMEOUT, &Transport::Direct).await,
        Err(VerifyError::KeySetUnavailable)
    );
    let (bad_base, bad_handle) = serve_http(503, b"down".to_vec()).await;
    assert_eq!(
        discover(&bad_base, TIMEOUT, &Transport::Direct).await,
        Err(VerifyError::KeySetUnavailable)
    );
    bad_handle.await.expect("bad server completes");

    let (missing_jwks, missing_handle) =
        serve_http(200, br#"{"issuer":"https://id.example.test"}"#.to_vec()).await;
    assert_eq!(
        discover(&missing_jwks, TIMEOUT, &Transport::Direct).await,
        Err(VerifyError::KeySetUnavailable)
    );
    missing_handle.await.expect("missing server completes");
}

#[tokio::test]
async fn userinfo_client_enforces_subject_match_verified_email_and_status_semantics() {
    let subject = Subject::new("usr_rauthy_42").expect("valid subject");

    let ok_body = serde_json::json!({
        "sub": "usr_rauthy_42",
        "email": "ada@example.test",
        "email_verified": true,
        "preferred_username": "ada",
    })
    .to_string()
    .into_bytes();
    let (ok_url, ok_handle) = serve_http(200, ok_body).await;
    let client = UserInfoClient::new(ok_url, TIMEOUT, &Transport::Direct).expect("client");
    let profile = client
        .fetch("bearer-token", &subject)
        .await
        .expect("userinfo ok");
    ok_handle.await.expect("server done");
    assert_eq!(
        profile,
        Some(VerifiedProfile {
            email: "ada@example.test".into(),
            display_name: Some("ada".into()),
        })
    );

    let wrong_sub_body = serde_json::json!({
        "sub": "usr_someone_else",
        "email": "ada@example.test",
        "email_verified": true,
    })
    .to_string()
    .into_bytes();
    let (wrong_url, wrong_handle) = serve_http(200, wrong_sub_body).await;
    let wrong_client = UserInfoClient::new(wrong_url, TIMEOUT, &Transport::Direct).expect("client");
    assert_eq!(
        wrong_client
            .fetch("bearer-token", &subject)
            .await
            .expect("mismatch is None"),
        None
    );
    wrong_handle.await.expect("server done");

    let (unauth_url, unauth_handle) = serve_http(401, b"{}".to_vec()).await;
    let unauth_client =
        UserInfoClient::new(unauth_url, TIMEOUT, &Transport::Direct).expect("client");
    assert_eq!(
        unauth_client
            .fetch("bearer-token", &subject)
            .await
            .expect("401 is None"),
        None
    );
    unauth_handle.await.expect("server done");

    let (err_url, err_handle) = serve_http(500, b"boom".to_vec()).await;
    let err_client = UserInfoClient::new(err_url, TIMEOUT, &Transport::Direct).expect("client");
    assert_eq!(
        err_client.fetch("bearer-token", &subject).await,
        Err(ClaimUnavailable::Unreachable)
    );
    err_handle.await.expect("server done");

    assert_eq!(
        UserInfoClient::new("not-a-url", TIMEOUT, &Transport::Direct).expect_err("invalid url"),
        ClaimUnavailable::Unreachable
    );
}
