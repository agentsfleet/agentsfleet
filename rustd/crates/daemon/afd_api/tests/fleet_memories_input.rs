//! What the memories surface accepts, and what it refuses before reaching the store.
#![cfg(feature = "test-util")]

use af_core::error_code;
use afd_auth::scope::{Scope, ScopeSet};
use axum::Router;
use http::{Method, StatusCode};

use crate::harness::{Fleet, OWNED_WORKSPACE, code_of, json_body, send};

const TENANT_KEY: &str = "ak_deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef";
const SUBJECT: &str = "user_2memories";
const FLEET: &str = "01924f4e-0000-7000-8000-00000000fee7";
const KEY: &str = "wrong-lesson";
const FLEET_SCOPES: ScopeSet = ScopeSet::from_scopes(&[Scope::FleetRead, Scope::FleetWrite]);
const OVER_THE_CEILING: i64 = 100_000;

const BAD_LIST_QUERIES: &[&str] = &[
    "limit=0",
    "limit=-5",
    "limit=abc",
    "limit=1.5",
    "starting_after=not-a-cursor",
    "starting_after=abc:key",
    "starting_after=2023-11-14T22:13:20Z:",
    "starting_after=2023-11-14T22:13:20Z:goal:current",
    "starting_after=1700000000000:01924f4e-0000-7000-8000-00000000fee7:goal:current",
    "starting_after=s:cHJvZA:019abc",
    "query=100%",
    "query=a%2",
    "limit=10&junk=%2",
];

fn router() -> Router {
    Fleet::new()
        .with_person(TENANT_KEY, SUBJECT, FLEET_SCOPES)
        .router()
}

fn listing(query: &str) -> String {
    format!("/v1/workspaces/{OWNED_WORKSPACE}/fleets/{FLEET}/memories?{query}")
}

fn item(key: &str) -> String {
    format!("/v1/workspaces/{OWNED_WORKSPACE}/fleets/{FLEET}/memories/{key}")
}

/// Invalid fleet ids, limits, cursors, query/key escapes, and limit-before-cursor precedence return 400.
#[tokio::test]
async fn memories_input_refusals_and_precedence_return_bad_request() {
    let router = router();

    let bad_fleet = format!("/v1/workspaces/{OWNED_WORKSPACE}/fleets/not-a-uuid/memories");
    let resp = send(&router, Method::GET, &bad_fleet, Some(TENANT_KEY), "").await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    assert_eq!(code_of(resp).await, error_code::INVALID_REQUEST.as_str());

    for &query in BAD_LIST_QUERIES {
        let resp = send(&router, Method::GET, &listing(query), Some(TENANT_KEY), "").await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{query}");
    }

    let both_wrong = send(
        &router,
        Method::GET,
        &listing("limit=0&starting_after=not-a-cursor"),
        Some(TENANT_KEY),
        "",
    )
    .await;
    let only_limit = send(
        &router,
        Method::GET,
        &listing("limit=0"),
        Some(TENANT_KEY),
        "",
    )
    .await;
    assert_eq!(both_wrong.status(), StatusCode::BAD_REQUEST);
    assert_eq!(only_limit.status(), StatusCode::BAD_REQUEST);
    let (wrong_doc, limit_doc) = (json_body(both_wrong).await, json_body(only_limit).await);
    for field in ["error_code", "title", "detail"] {
        assert_eq!(wrong_doc.get(field), limit_doc.get(field), "{field}");
    }

    for key in ["bad%2", "bad%", "bad%zz"] {
        let resp = send(&router, Method::DELETE, &item(key), Some(TENANT_KEY), "").await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{key}");
        assert_eq!(
            code_of(resp).await,
            error_code::INVALID_REQUEST.as_str(),
            "{key}"
        );
    }
}

/// Clamped over-ceiling limits, valid listings, and valid percent-encoded deletes reach the store (503).
#[tokio::test]
async fn memories_valid_inputs_reach_the_store_and_answer_503() {
    let router = router();
    let over = format!("limit={OVER_THE_CEILING}");
    let cursor = format!("starting_after=2023-11-14T22:13:20Z:{FLEET}:goal:current");

    for query in [
        "",
        "limit=5",
        over.as_str(),
        "category=core",
        "query=monday",
        "query=hello+world",
        cursor.as_str(),
    ] {
        let resp = send(&router, Method::GET, &listing(query), Some(TENANT_KEY), "").await;
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE, "{query}");
        assert_eq!(
            code_of(resp).await,
            error_code::INTERNAL_DB_UNAVAILABLE.as_str(),
            "{query}"
        );
    }

    for key in [KEY, "style%2Fkey", "path+plus", "path%20space", "100%25"] {
        let resp = send(&router, Method::DELETE, &item(key), Some(TENANT_KEY), "").await;
        assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE, "{key}");
        assert_eq!(
            code_of(resp).await,
            error_code::INTERNAL_DB_UNAVAILABLE.as_str(),
            "{key}"
        );
    }
}
