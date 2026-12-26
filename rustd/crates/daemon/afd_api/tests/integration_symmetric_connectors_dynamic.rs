//! Dynamic webhook verification integration suite for Jira Cloud (`Bearer HS256 JWT`
//! + optional manual HMAC fallback) and `GET` URL validation probes.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration test preconditions should fail loudly"
)]

use af_core::error_code;
use af_crypto::signature::testing::Rs256Signer;
use af_webhook::Scheme;
use afd_connector::Provider;
use afd_db::test_util::mint_id;
use http::header::HeaderName;
use http::{Method, StatusCode};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde_json::{Value, json};

use super::harness::{self, json_body, send_with_headers};
use super::integration_symmetric_connectors::SymmetricFixture;
use super::integration_symmetric_connectors_zoho_jwks::{post_zoho_jwt, sign_zoho_jwt};
use crate::harness::webhook::{name, signature};

pub(super) fn sign_jira_bearer(
    client_secret: &[u8],
    exp_offset_secs: i64,
    kid: Option<&str>,
) -> String {
    let now = harness::frozen_unix_seconds();
    let mut header = Header::new(Algorithm::HS256);
    header.kid = kid.map(str::to_owned);
    let key = EncodingKey::from_secret(client_secret).expect("non-empty secret");
    let tok = encode(
        &header,
        &json!({ "iss": "jira", "exp": now + exp_offset_secs }),
        &key,
    )
    .expect("jira hs256 jwt");
    format!("Bearer {tok}")
}

pub(super) async fn assert_problem(res: axum::response::Response, status: StatusCode, code: &str) {
    assert_eq!(res.status(), status);
    let body = json_body(res).await;
    assert_eq!(body.get("error_code").and_then(Value::as_str), Some(code));
}

async fn post_jira_signed(
    router: &axum::Router,
    path: &str,
    secret: &[u8],
    body: &str,
) -> axum::response::Response {
    let sig = signature(Scheme::JiraHub, secret, body.as_bytes());
    let header = (name(Scheme::JiraHub.signature_header()), sig.as_str());
    send_with_headers(router, Method::POST, path, None, body, &[header]).await
}

async fn post_jira_bearer(
    router: &axum::Router,
    path: &str,
    auth: &str,
    body: &str,
) -> axum::response::Response {
    send_with_headers(
        router,
        Method::POST,
        path,
        None,
        body,
        &[(HeaderName::from_static("authorization"), auth)],
    )
    .await
}

async fn assert_get_validation_probes(router: &axum::Router) {
    let ok = send_with_headers(
        router,
        Method::GET,
        "/v1/connectors/zoho/events?account_id=org-1",
        None,
        "",
        &[],
    )
    .await;
    assert_eq!(ok.status(), StatusCode::OK);
    for denied in ["slack", "jira", "linear", "unknown"] {
        let res = send_with_headers(
            router,
            Method::GET,
            &format!("/v1/connectors/{denied}/events"),
            None,
            "",
            &[],
        )
        .await;
        assert_problem(
            res,
            StatusCode::NOT_FOUND,
            error_code::CONNECTOR_UNKNOWN.as_str(),
        )
        .await;
    }
}

async fn assert_jira_bearer_and_hmac(
    router: &axum::Router,
    path: &str,
    client_secret: &[u8],
    manual_secret: &[u8],
) {
    let body = json!({
        "webhookEvent": "jira:issue_created",
        "issue": { "key": "OPS-99", "fields": { "summary": "DB failover" } }
    })
    .to_string();
    let sig_bad = error_code::WEBHOOK_SIGNATURE_INVALID.as_str();
    let stale = error_code::WEBHOOK_TIMESTAMP_STALE.as_str();
    for (auth, code) in [
        (sign_jira_bearer(b"wrong-secret", 60, None), sig_bad),
        (sign_jira_bearer(client_secret, -60, None), stale),
        ("Basic Zm9vOmJhcg==".to_owned(), sig_bad),
    ] {
        let res = post_jira_bearer(router, path, &auth, &body).await;
        assert_problem(res, StatusCode::UNAUTHORIZED, code).await;
    }
    let ok_jwt = post_jira_bearer(
        router,
        path,
        &sign_jira_bearer(client_secret, 60, None),
        &body,
    )
    .await;
    assert_eq!(ok_jwt.status(), StatusCode::OK);
    for bad_path in [
        path,
        "/v1/connectors/jira/events",
        "/v1/connectors/jira/events?account_id=unmapped",
    ] {
        let res = post_jira_signed(router, bad_path, b"wrong", &body).await;
        assert_problem(res, StatusCode::UNAUTHORIZED, sig_bad).await;
    }
    let body2 = json!({
        "webhookEvent": "jira:issue_created",
        "issue": { "key": "OPS-100", "fields": { "summary": "Manual HMAC fallback" } }
    })
    .to_string();
    assert_eq!(
        post_jira_signed(router, path, manual_secret, &body2)
            .await
            .status(),
        StatusCode::OK
    );
}

/// Jira OAuth 2.0 `Bearer HS256 JWT`, manual workspace HMAC fallback, and `GET`
/// URL validation probes admit valid deliveries and fail closed with exact codes.
#[tokio::test]
async fn integration_jira_inbound_bearer_and_hmac_events() {
    let fixture = SymmetricFixture::create().await;
    fixture.seed().await;
    let (client_secret, manual_secret) = (
        b"jira-platform-oauth-client-secret",
        b"jira-manual-admin-secret",
    );
    fixture
        .seal(
            &fixture.admin,
            &Provider::Jira.app_key(),
            afd_vault::Kind::PlatformKey,
            r#"{"client_id":"jira-cid","client_secret":"jira-platform-oauth-client-secret"}"#,
        )
        .await;
    fixture
        .seal_tenant(
            &fixture.tenant,
            "jira-webhook-secret",
            afd_vault::Kind::WebhookSecret,
            r#"{"webhook_secret":"jira-manual-admin-secret"}"#,
        )
        .await;
    let cloud = format!("cloud-jira-{}", mint_id());
    fixture
        .seed_install_and_trigger(Provider::Jira, &cloud, &["issue_created"])
        .await;
    let router = fixture.router();
    assert_get_validation_probes(&router).await;
    let path = format!("/v1/connectors/jira/events?account_id={cloud}");
    assert_jira_bearer_and_hmac(&router, &path, client_secret, manual_secret).await;

    let rows = fixture.turns_reply_rows().await;
    assert_eq!(rows.len(), 2);
    for (needle, row) in ["OPS-99", "OPS-100"].into_iter().zip(rows.iter()) {
        assert_eq!(row.0.as_deref(), Some("jira"));
        assert!(row.1.as_deref().is_some_and(|a| a.contains(needle)));
    }
    fixture.cleanup().await;
}

async fn assert_bearer_unconfigured_and_non_utf8(
    fixture: &SymmetricFixture,
    router: &axum::Router,
    jira_path: &str,
) {
    let unconf = error_code::WEBHOOK_CREDENTIAL_NOT_CONFIGURED.as_str();
    let tok = sign_jira_bearer(b"any", 60, None);
    assert_problem(
        post_jira_bearer(router, jira_path, &tok, "{}").await,
        StatusCode::UNAUTHORIZED,
        unconf,
    )
    .await;
    assert_problem(
        post_jira_bearer(&fixture.router_without_admin(), jira_path, &tok, "{}").await,
        StatusCode::UNAUTHORIZED,
        unconf,
    )
    .await;
    let mut req = http::Request::builder()
        .method(Method::POST)
        .uri(jira_path)
        .body(axum::body::Body::from("{}"))
        .expect("req");
    req.headers_mut().insert(
        http::header::AUTHORIZATION,
        http::HeaderValue::from_bytes(b"\xff").expect("raw bytes"),
    );
    let res = tower::ServiceExt::oneshot(router.clone(), req)
        .await
        .expect("response");
    assert_problem(
        res,
        StatusCode::UNAUTHORIZED,
        error_code::WEBHOOK_SIGNATURE_INVALID.as_str(),
    )
    .await;
}

/// Unconfigured Jira app, missing manual HMAC secret, and missing Zoho `webhook_id` fail closed.
#[tokio::test]
async fn integration_dynamic_webhooks_fail_closed_when_secrets_or_hook_id_missing() {
    let fixture = SymmetricFixture::create().await;
    fixture.seed().await;
    let (jira_cloud, zoho_org) = (
        format!("cloud-unconf-{}", mint_id()),
        format!("zoho-nohook-{}", mint_id()),
    );
    fixture
        .seed_install_and_trigger(Provider::Jira, &jira_cloud, &["issue_created"])
        .await;
    fixture
        .seed_install_with_metadata(Provider::Zoho, &zoho_org, &["Ticket_Add"], json!({}))
        .await;
    let router = fixture.router();
    let jira_path = format!("/v1/connectors/jira/events?account_id={jira_cloud}");
    let sig_bad = error_code::WEBHOOK_SIGNATURE_INVALID.as_str();

    assert_bearer_unconfigured_and_non_utf8(&fixture, &router, &jira_path).await;
    assert_problem(
        post_jira_signed(&router, &jira_path, b"any", "{}").await,
        StatusCode::UNAUTHORIZED,
        sig_bad,
    )
    .await;
    let jwt = sign_zoho_jwt(&Rs256Signer::generate(), "k1", &zoho_org, "hook", 60_000);
    assert_problem(
        post_zoho_jwt(&router, &zoho_org, &jwt, "{}").await,
        StatusCode::UNAUTHORIZED,
        sig_bad,
    )
    .await;
    fixture.cleanup().await;
}
