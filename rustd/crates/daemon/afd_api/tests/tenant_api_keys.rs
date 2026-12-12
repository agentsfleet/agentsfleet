//! The tenant API-key routes through the real router and provider seam.
#![cfg(feature = "test-util")]

use crate::harness;
use crate::harness::detail_of;

use afd_auth::scope::{Scope, ScopeSet};
use afd_tenant::error::{DETAIL_APIKEY_ID, DETAIL_PROVIDER_UNAVAILABLE};
use http::{Method, StatusCode};

use self::harness::Fleet;

const KEYS: &str = "/v1/api-keys";
const KEY: &str = "/v1/api-keys/ak_0195b4ba_8d3a_7f13";
const BAD_KEY: &str = "/v1/api-keys/bad.key.id";
const CREDENTIAL: &str = "ak_42abcdef42abcdef42abcdef42abcdef42abcdef42abcdef42abcdef42abcdef";
const SUBJECT: &str = "user_2apikeys";
const READ: ScopeSet = ScopeSet::from_scopes(&[Scope::ApikeyRead]);
const WRITE: ScopeSet = ScopeSet::from_scopes(&[Scope::ApikeyWrite]);
const ADMIN: ScopeSet = ScopeSet::from_scopes(&[Scope::ApikeyAdmin]);

async fn send(
    scopes: ScopeSet,
    method: Method,
    path: &str,
    credential: Option<&str>,
    body: &str,
) -> axum::response::Response {
    let router = Fleet::new()
        .with_person(CREDENTIAL, SUBJECT, scopes)
        .router();
    harness::send(&router, method, path, credential, body).await
}

async fn assert_store_reached(response: axum::response::Response, case: &str) {
    assert_eq!(
        response.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "{case}: the API-key provider seam is the first unavailable dependency"
    );
    assert_eq!(
        detail_of(response).await,
        DETAIL_PROVIDER_UNAVAILABLE,
        "{case}: the refusal belongs to the identity provider"
    );
}

#[tokio::test]
async fn valid_requests_reach_the_provider_store() {
    let cases = [
        (READ, Method::GET, KEYS, "", "list"),
        (
            WRITE,
            Method::POST,
            KEYS,
            r#"{"key_name":"deploy"}"#,
            "mint",
        ),
        (WRITE, Method::PATCH, KEY, r#"{"active":false}"#, "revoke"),
        (ADMIN, Method::DELETE, KEY, "", "delete"),
    ];
    for (scopes, method, path, body, case) in cases {
        let response = send(scopes, method, path, Some(CREDENTIAL), body).await;
        assert_store_reached(response, case).await;
    }
}

#[tokio::test]
async fn mint_rejects_unreadable_and_invalid_bodies_before_tenant_lookup() {
    for body in [
        "{not json".to_owned(),
        r#"{"key_name":""}"#.to_owned(),
        r#"{"key_name":"contains spaces"}"#.to_owned(),
    ] {
        let response = send(WRITE, Method::POST, KEYS, Some(CREDENTIAL), &body).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
    }
}

#[tokio::test]
async fn revoke_requires_an_identifier_and_the_one_supported_intent() {
    let bad_id = send(
        WRITE,
        Method::PATCH,
        BAD_KEY,
        Some(CREDENTIAL),
        r#"{"active":false}"#,
    )
    .await;
    assert_eq!(bad_id.status(), StatusCode::BAD_REQUEST);
    assert_eq!(detail_of(bad_id).await, DETAIL_APIKEY_ID);

    for body in ["{not json", r"{}"] {
        let response = send(WRITE, Method::PATCH, KEY, Some(CREDENTIAL), body).await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{body}");
    }
    let unsupported = send(
        WRITE,
        Method::PATCH,
        KEY,
        Some(CREDENTIAL),
        r#"{"active":true}"#,
    )
    .await;
    assert_eq!(unsupported.status(), StatusCode::CONFLICT);
}

#[tokio::test]
async fn delete_rejects_an_invalid_identifier_before_tenant_lookup() {
    let response = send(ADMIN, Method::DELETE, BAD_KEY, Some(CREDENTIAL), "").await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(detail_of(response).await, DETAIL_APIKEY_ID);
}

#[tokio::test]
async fn list_refuses_bad_page_controls_and_accepts_its_boundaries() {
    for wrong in ["0", "101", "abc", "-1"] {
        let path = format!("{KEYS}?limit={wrong}");
        let response = send(READ, Method::GET, &path, Some(CREDENTIAL), "").await;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
    }

    for accepted in [
        format!("{KEYS}?limit=1"),
        format!("{KEYS}?limit=100&sort=created_at"),
        format!("{KEYS}?sort=key_name"),
    ] {
        let response = send(READ, Method::GET, &accepted, Some(CREDENTIAL), "").await;
        assert_store_reached(response, &accepted).await;
    }
}
