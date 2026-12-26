//! `OpenID` Connect discovery and `/userinfo` verified-email resolution tests.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::time::Duration;

use afd_auth::principal::Subject;
use afd_auth::verifier::{VerifiedProfile, VerifyError};
use afd_identity::provider::USER_MAX_RESPONSE_BYTES;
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

async fn serve_discovery(
    make_body: impl FnOnce(&str) -> serde_json::Value,
) -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("loopback listener");
    let addr = listener.local_addr().expect("bound addr");
    let base = format!("http://{addr}");
    let body = make_body(&base).to_string().into_bytes();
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
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        );
        drop(socket.write_all(head.as_bytes()).await);
        drop(socket.write_all(&body).await);
        drop(socket.shutdown().await);
    });
    (base, handle)
}

#[tokio::test]
async fn oidc_discovery_reads_same_origin_endpoints_and_rejects_mismatched_or_off_origin() {
    let (base, handle) = serve_discovery(|origin| {
        serde_json::json!({
            "issuer": format!("{origin}/"),
            "jwks_uri": format!("{origin}/oidc/certs"),
            "userinfo_endpoint": format!("{origin}/oidc/userinfo"),
        })
    })
    .await;
    let doc = discover(&base, TIMEOUT, &Transport::Direct)
        .await
        .expect("discovery parses");
    handle.await.expect("server completes");
    assert_eq!(&*doc.issuer, format!("{base}/"));
    assert_eq!(&*doc.jwks_uri, format!("{base}/oidc/certs"));
    assert_eq!(
        doc.userinfo_endpoint.as_deref(),
        Some(format!("{base}/oidc/userinfo").as_str())
    );

    // Issuer mismatch (RFC 8414 §3.3) is refused.
    let (mismatch_base, mismatch_handle) = serve_discovery(|origin| {
        serde_json::json!({
            "issuer": "https://other.example.test",
            "jwks_uri": format!("{origin}/oidc/certs"),
        })
    })
    .await;
    assert_eq!(
        discover(&mismatch_base, TIMEOUT, &Transport::Direct).await,
        Err(VerifyError::KeySetUnavailable)
    );
    mismatch_handle.await.expect("mismatch server completes");

    // Off-origin jwks_uri is refused.
    let (off_base, off_handle) = serve_discovery(|origin| {
        serde_json::json!({
            "issuer": origin,
            "jwks_uri": "https://evil.example.test/certs",
        })
    })
    .await;
    assert_eq!(
        discover(&off_base, TIMEOUT, &Transport::Direct).await,
        Err(VerifyError::KeySetUnavailable)
    );
    off_handle.await.expect("off-origin server completes");

    // Blank issuer, 503, and missing jwks_uri are refused.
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
        serve_discovery(|origin| serde_json::json!({ "issuer": origin })).await;
    assert_eq!(
        discover(&missing_jwks, TIMEOUT, &Transport::Direct).await,
        Err(VerifyError::KeySetUnavailable)
    );
    missing_handle.await.expect("missing server completes");
}

#[tokio::test]
async fn userinfo_client_enforces_subject_verified_email_safe_urls_and_status_semantics() {
    let subject = Subject::new("usr_rauthy_42").expect("valid subject");

    // Blank/null `name` falls back to `preferred_username`.
    let ok_body = serde_json::json!({
        "sub": "usr_rauthy_42",
        "email": "ada@example.test",
        "email_verified": true,
        "name": "   ",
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

    for status in [400_u16, 401_u16] {
        let (code_url, code_handle) = serve_http(status, b"{}".to_vec()).await;
        let code_client =
            UserInfoClient::new(code_url, TIMEOUT, &Transport::Direct).expect("client");
        assert_eq!(
            code_client
                .fetch("bearer-token", &subject)
                .await
                .expect("client refusal is None"),
            None
        );
        code_handle.await.expect("server done");
    }

    let (err_url, err_handle) = serve_http(500, b"boom".to_vec()).await;
    let err_client = UserInfoClient::new(err_url, TIMEOUT, &Transport::Direct).expect("client");
    assert_eq!(
        err_client.fetch("bearer-token", &subject).await,
        Err(ClaimUnavailable::Unreachable)
    );
    err_handle.await.expect("server done");

    for rejected in [
        "not-a-url",
        "ftp://idp.example.test/userinfo",
        "http://idp.example.test/userinfo",
        "https://user:pass@idp.example.test/userinfo",
    ] {
        assert_eq!(
            UserInfoClient::new(rejected, TIMEOUT, &Transport::Direct).expect_err(rejected),
            ClaimUnavailable::Unreachable
        );
    }
    let _https = UserInfoClient::new(
        "https://idp.example.test/userinfo",
        TIMEOUT,
        &Transport::Direct,
    )
    .expect("https userinfo accepted");
}

#[tokio::test]
async fn oidc_discovery_and_userinfo_reject_oversized_malformed_and_unreachable_responses() {
    let subject = Subject::new("usr_rauthy_43").expect("valid subject");

    let (bad_json_url, bad_json_handle) = serve_http(200, b"not-json".to_vec()).await;
    assert_eq!(
        discover(&bad_json_url, TIMEOUT, &Transport::Direct).await,
        Err(VerifyError::KeySetUnavailable)
    );
    bad_json_handle.await.expect("bad json server done");

    let huge_discovery = vec![b' '; USER_MAX_RESPONSE_BYTES + 1];
    let (huge_disc_url, huge_disc_handle) = serve_http(200, huge_discovery).await;
    assert_eq!(
        discover(&huge_disc_url, TIMEOUT, &Transport::Direct).await,
        Err(VerifyError::KeySetUnavailable)
    );
    huge_disc_handle.await.expect("huge discovery server done");

    let (off_scheme_base, off_scheme_handle) = serve_discovery(|origin| {
        serde_json::json!({
            "issuer": origin,
            "jwks_uri": "http://remote.example.test/certs",
        })
    })
    .await;
    assert_eq!(
        discover(&off_scheme_base, TIMEOUT, &Transport::Direct).await,
        Err(VerifyError::KeySetUnavailable)
    );
    off_scheme_handle.await.expect("off-scheme server done");

    let dead = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("dead port");
    let dead_url = format!("http://{}/userinfo", dead.local_addr().expect("addr"));
    drop(dead);
    let dead_client = UserInfoClient::new(dead_url, TIMEOUT, &Transport::Direct).expect("client");
    assert_eq!(
        dead_client.fetch("bearer-token", &subject).await,
        Err(ClaimUnavailable::Unreachable)
    );

    let huge_userinfo = vec![b'a'; USER_MAX_RESPONSE_BYTES + 1];
    let (huge_ui_url, huge_ui_handle) = serve_http(200, huge_userinfo).await;
    let huge_ui_client =
        UserInfoClient::new(huge_ui_url, TIMEOUT, &Transport::Direct).expect("client");
    assert_eq!(
        huge_ui_client.fetch("bearer-token", &subject).await,
        Err(ClaimUnavailable::Unreachable)
    );
    huge_ui_handle.await.expect("huge userinfo server done");
}
