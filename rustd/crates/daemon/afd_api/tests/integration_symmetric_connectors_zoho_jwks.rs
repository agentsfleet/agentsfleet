//! Zoho Desk `X-ZDesk-JWT` RS256 JWKS verification, key rotation, and refusal
//! code integration proofs.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration test preconditions should fail loudly"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_core::error_code;
use af_crypto::signature::testing::Rs256Signer;
use afd_connector::Provider;
use afd_db::test_util::mint_id;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http::header::HeaderName;
use http::{Method, StatusCode};
use serde_json::json;

use super::harness::{self, send_with_headers};
use super::integration_symmetric_connectors::SymmetricFixture;
use super::integration_symmetric_connectors_dynamic::{assert_problem, sign_jira_bearer};

fn jwk_doc(signer: &Rs256Signer, kid: &str) -> String {
    let (modulus, exponent) = signer.public_components();
    let n = URL_SAFE_NO_PAD.encode(modulus);
    let e = URL_SAFE_NO_PAD.encode(exponent);
    format!(
        r#"{{"keys":[{{"kty":"RSA","use":"sig","alg":"RS256","kid":"{kid}","n":"{n}","e":"{e}"}}]}}"#
    )
}

pub(super) async fn start_zoho_jwks_fixture(
    first_signer: &Rs256Signer,
    first_kid: &str,
    rotated: Option<(&Rs256Signer, &str)>,
) -> (String, tokio::task::JoinHandle<std::io::Result<()>>) {
    let doc1 = jwk_doc(first_signer, first_kid);
    let doc2 = rotated.map_or_else(|| doc1.clone(), |(s, k)| jwk_doc(s, k));
    let hits = Arc::new(AtomicUsize::new(0));
    let app = axum::Router::new().route(
        "/.well-known/jwks.json",
        axum::routing::get(move || {
            let hits = Arc::clone(&hits);
            let first = doc1.clone();
            let second = doc2.clone();
            async move {
                if hits.fetch_add(1, Ordering::SeqCst) == 0 {
                    first
                } else {
                    second
                }
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind jwks");
    let origin = format!("http://{}", listener.local_addr().expect("addr"));
    let handle = tokio::spawn(async move { axum::serve(listener, app).await });
    (origin, handle)
}

pub(super) fn sign_zoho_jwt(
    signer: &Rs256Signer,
    kid: &str,
    org_id: &str,
    webhook_id: &str,
    exp_offset_ms: i64,
) -> String {
    let now_ms = harness::frozen_unix_seconds() * 1_000;
    let header = URL_SAFE_NO_PAD.encode(format!(r#"{{"alg":"RS256","typ":"JWT","kid":"{kid}"}}"#));
    let payload = URL_SAFE_NO_PAD.encode(
        json!({
            "iss": format!("orgId:{org_id}"),
            "aud": format!("webhookId:{webhook_id}"),
            "iat": now_ms - 1_000,
            "exp": now_ms + exp_offset_ms,
        })
        .to_string(),
    );
    let signing_input = format!("{header}.{payload}");
    let sig = signer.sign(signing_input.as_bytes());
    format!("{signing_input}.{}", URL_SAFE_NO_PAD.encode(sig))
}

pub(super) async fn post_zoho_jwt(
    router: &axum::Router,
    org_id: &str,
    jwt: &str,
    body: &str,
) -> axum::response::Response {
    let path = format!("/v1/connectors/zoho/events?account_id={org_id}");
    send_with_headers(
        router,
        Method::POST,
        &path,
        None,
        body,
        &[(HeaderName::from_static("x-zdesk-jwt"), jwt)],
    )
    .await
}

async fn assert_zoho_bad_tokens(
    router: &axum::Router,
    zoho_org: &str,
    zoho_hook: &str,
    signer1: &Rs256Signer,
    zoho_body: &str,
) {
    let sig_bad = error_code::WEBHOOK_SIGNATURE_INVALID.as_str();
    let stale = error_code::WEBHOOK_TIMESTAMP_STALE.as_str();
    let no_hdr = send_with_headers(
        router,
        Method::POST,
        &format!("/v1/connectors/zoho/events?account_id={zoho_org}"),
        None,
        zoho_body,
        &[],
    )
    .await;
    assert_problem(no_hdr, StatusCode::UNAUTHORIZED, sig_bad).await;
    let hs_with_kid = sign_jira_bearer(b"hs256-not-rs256", 60, Some("zoho-k1"))
        .trim_start_matches("Bearer ")
        .to_owned();
    for (jwt, code) in [
        ("not-a-jwt".to_owned(), sig_bad),
        (hs_with_kid, sig_bad),
        (
            sign_zoho_jwt(signer1, "", zoho_org, zoho_hook, 60_000),
            sig_bad,
        ),
        (
            sign_zoho_jwt(signer1, "zoho-k1", "other-org", zoho_hook, 60_000),
            sig_bad,
        ),
        (
            sign_zoho_jwt(signer1, "zoho-k1", zoho_org, "wrong-hook", 60_000),
            sig_bad,
        ),
        (
            sign_zoho_jwt(signer1, "zoho-k1", zoho_org, zoho_hook, -60_000),
            stale,
        ),
    ] {
        let res = post_zoho_jwt(router, zoho_org, &jwt, zoho_body).await;
        assert_problem(res, StatusCode::UNAUTHORIZED, code).await;
    }
}

async fn assert_zoho_unmapped_and_missing_account(
    router: &axum::Router,
    zoho_org: &str,
    zoho_hook: &str,
    signer1: &Rs256Signer,
    zoho_body: &str,
) {
    let sig_bad = error_code::WEBHOOK_SIGNATURE_INVALID.as_str();
    let valid_jwt = sign_zoho_jwt(signer1, "zoho-k1", zoho_org, zoho_hook, 60_000);
    let no_account = send_with_headers(
        router,
        Method::POST,
        "/v1/connectors/zoho/events",
        None,
        "{}",
        &[(HeaderName::from_static("x-zdesk-jwt"), &valid_jwt)],
    )
    .await;
    assert_problem(no_account, StatusCode::UNAUTHORIZED, sig_bad).await;
    let unmapped_jwt = sign_zoho_jwt(signer1, "zoho-k1", "unmapped-org", zoho_hook, 60_000);
    let unmapped = post_zoho_jwt(router, "unmapped-org", &unmapped_jwt, zoho_body).await;
    assert_problem(unmapped, StatusCode::UNAUTHORIZED, sig_bad).await;
}

async fn assert_zoho_rotation_and_unavailable(
    fixture: &SymmetricFixture,
    router: &axum::Router,
    zoho_org: &str,
    zoho_hook: &str,
    signer1: &Rs256Signer,
    signer2: &Rs256Signer,
    zoho_body: &str,
) {
    let k1 = sign_zoho_jwt(signer1, "zoho-k1", zoho_org, zoho_hook, 60_000);
    assert_eq!(
        post_zoho_jwt(router, zoho_org, &k1, zoho_body)
            .await
            .status(),
        StatusCode::OK
    );
    let body_rot = json!([{
        "orgId": zoho_org,
        "eventType": "Ticket_Add",
        "payload": { "id": "tk-503", "subject": "Rotated key ticket" }
    }])
    .to_string();
    let k2 = sign_zoho_jwt(signer2, "zoho-k2", zoho_org, zoho_hook, 60_000);
    assert_eq!(
        post_zoho_jwt(router, zoho_org, &k2, &body_rot)
            .await
            .status(),
        StatusCode::OK
    );

    let missing_kid = sign_zoho_jwt(signer2, "zoho-missing", zoho_org, zoho_hook, 60_000);
    let unknown = post_zoho_jwt(router, zoho_org, &missing_kid, &body_rot).await;
    assert_problem(
        unknown,
        StatusCode::UNAUTHORIZED,
        error_code::WEBHOOK_SIGNATURE_INVALID.as_str(),
    )
    .await;

    let dead_router = fixture.router_with_connector_endpoint("http://127.0.0.1:1".to_owned());
    let unavailable = post_zoho_jwt(&dead_router, zoho_org, &k1, &body_rot).await;
    assert_problem(
        unavailable,
        StatusCode::SERVICE_UNAVAILABLE,
        error_code::AUTH_UNAVAILABLE.as_str(),
    )
    .await;
}

/// Zoho Desk `X-ZDesk-JWT` RS256 JWKS verifies regional keys, rotates on `kid`
/// miss, populates reply metadata, and returns exact RFC 7807 codes on refusal.
#[tokio::test]
async fn integration_zoho_inbound_jwks_and_key_rotation() {
    let fixture = SymmetricFixture::create().await;
    fixture.seed().await;
    let (signer1, signer2) = (Rs256Signer::generate(), Rs256Signer::generate());
    let (jwks_origin, jwks_server) =
        start_zoho_jwks_fixture(&signer1, "zoho-k1", Some((&signer2, "zoho-k2"))).await;
    let (zoho_org, zoho_hook) = (format!("zoho-org-{}", mint_id()), "zoho-hook-42");
    fixture
        .seed_install_with_metadata(
            Provider::Zoho,
            &zoho_org,
            &["Ticket_Add"],
            json!({ "webhook_id": zoho_hook, "api_domain": "https://desk.zoho.in" }),
        )
        .await;

    let router = fixture.router_with_connector_endpoint(jwks_origin);
    let zoho_body = json!([
        { "orgId": zoho_org, "eventType": "Ticket_Add", "payload": { "id": "tk-501", "subject": "Billing question" } },
        { "orgId": zoho_org, "eventType": "Ticket_Add", "payload": { "id": "tk-502", "subject": "Second batched ticket" } }
    ])
    .to_string();
    assert_zoho_bad_tokens(&router, &zoho_org, zoho_hook, &signer1, &zoho_body).await;
    assert_zoho_unmapped_and_missing_account(&router, &zoho_org, zoho_hook, &signer1, &zoho_body)
        .await;
    assert_zoho_rotation_and_unavailable(
        &fixture, &router, &zoho_org, zoho_hook, &signer1, &signer2, &zoho_body,
    )
    .await;

    let rows = fixture.turns_reply_rows().await;
    assert_eq!(rows.len(), 3);
    for (needle, row) in ["tk-501", "tk-502", "tk-503"].into_iter().zip(rows.iter()) {
        assert_eq!(row.0.as_deref(), Some("zoho"));
        assert!(row.1.as_deref().is_some_and(|a| a.contains(needle)));
    }
    jwks_server.abort();
    fixture.cleanup().await;
}
