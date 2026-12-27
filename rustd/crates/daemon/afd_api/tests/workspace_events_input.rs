//! What the two event listings refuse about the query string, and what reaches the store.
#![cfg(feature = "test-util")]

use af_core::error_code;
use af_core::id::Uuid7;
use afd_auth::scope::{Scope, ScopeSet};
use afd_turns::view::Cursor;
use axum::Router;
use http::{Method, StatusCode};
use serde_json::Value;

use crate::harness::{Fleet, OWNED_WORKSPACE, detail_of, json_body, send};

const TENANT_KEY: &str = "ak_1a1a1a1adecafbaddecafbaddecafbaddecafbaddecafbaddecafbaddecafbad";
const SUBJECT: &str = "user_2events_input";
const FLEET: &str = "01924f4e-0000-7000-8000-00000000f1ee";
const FLEET_READ: ScopeSet = ScopeSet::from_scopes(&[Scope::FleetRead]);

const DETAIL_LIMIT: &str = "limit must be between 1 and 100";
const DETAIL_WINDOW_AMBIGUOUS: &str = "since_and_cursor_mutually_exclusive";
const DETAIL_ACTOR_AMBIGUOUS: &str = "actor_and_actor_prefix_mutually_exclusive";
const DETAIL_FLEET_ID: &str = "fleet_id must be a UUIDv7";
const DETAIL_SINCE: &str = "invalid_since_format: use Go-style duration (15s, 30m, 2h, 7d) or RFC 3339 (YYYY-MM-DDTHH:MM:SSZ)";
const DETAIL_CURSOR: &str = "invalid cursor";
const DETAIL_UNAVAILABLE: &str = "Database unavailable";

const FROZEN: jiff::Timestamp = jiff::Timestamp::constant(1_760_000_000, 0);
const CURSOR_EVENT: &str = "0199a0b0-0000-7000-8000-000000000001";

const WORKSPACE_REFUSALS: &[(&str, &str)] = &[
    ("?limit=0", DETAIL_LIMIT),
    ("?limit=101", DETAIL_LIMIT),
    ("?limit=-1", DETAIL_LIMIT),
    ("?limit=abc", DETAIL_LIMIT),
    ("?limit=9223372036854775808", DETAIL_LIMIT),
    ("?limit=1.5", DETAIL_LIMIT),
    ("?limit=1e2", DETAIL_LIMIT),
    ("?limit=0&cursor=zzz&since=garbage", DETAIL_LIMIT),
    ("?cursor=not-base64!!", DETAIL_CURSOR),
    ("?cursor=", DETAIL_CURSOR),
    ("?cursor=bm8tc2VwYXJhdG9y", DETAIL_CURSOR),
    ("?cursor=bm90YW51bWJlcjowMUhaUQ", DETAIL_CURSOR),
    ("?cursor=MTczNTY4OTYwMDAwMDo", DETAIL_CURSOR),
    (
        "?cursor=MTp4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHh4eHg",
        DETAIL_CURSOR,
    ),
    ("?since=-5m", DETAIL_SINCE),
    ("?since=s", DETAIL_SINCE),
    ("?since=", DETAIL_SINCE),
    ("?since=garbage", DETAIL_SINCE),
    ("?since=2025-01-01T00:00:00", DETAIL_SINCE),
    ("?since=2025-01-01T00:00:00+00:00", DETAIL_SINCE),
    ("?since=2026-02-31T00:00:00Z", DETAIL_SINCE),
    ("?actor=steer:*&actor_prefix=steer:", DETAIL_ACTOR_AMBIGUOUS),
    (
        "?actor=a&actor_prefix=b&cursor=x&since=1h",
        DETAIL_WINDOW_AMBIGUOUS,
    ),
    ("?fleet_id=not-a-uuid", DETAIL_FLEET_ID),
    ("?fleet_id=not-a-uuid&since=garbage", DETAIL_FLEET_ID),
];

const SHARED_REFUSALS: &[(&str, &str)] = &[
    ("?limit=0", DETAIL_LIMIT),
    ("?since=garbage", DETAIL_SINCE),
    ("?cursor=not-base64!!", DETAIL_CURSOR),
    ("?actor=a&actor_prefix=b", DETAIL_ACTOR_AMBIGUOUS),
    ("?cursor=x&since=1h", DETAIL_WINDOW_AMBIGUOUS),
];

const WORKSPACE_ACCEPTED: &[&str] = &[
    "",
    "?limit=",
    "?limit=1",
    "?limit=100",
    "?limit=50",
    "?since=15s",
    "?since=30m",
    "?since=2h",
    "?since=7d",
    "?since=0s",
    "?since=2025-01-01T00:00:00Z",
    "?since=2025-01-01T00:00:00.5Z",
    "?since=2025-01-01T00:00:00%2B00:00",
    "?actor=steer:*",
    "?actor=webhook:github",
    "?actor_prefix=webhook:",
    "?actor_prefix=",
];

fn workspace_history(suffix: &str) -> String {
    format!("/v1/workspaces/{OWNED_WORKSPACE}/turns{suffix}")
}

fn fleet_history(suffix: &str) -> String {
    format!("/v1/workspaces/{OWNED_WORKSPACE}/fleets/{FLEET}/turns{suffix}")
}

fn router() -> Router {
    Fleet::new()
        .with_person(TENANT_KEY, SUBJECT, FLEET_READ)
        .router()
}

async fn assert_refused(router: &Router, path: &str, expected: &str) {
    let response = send(router, Method::GET, path, Some(TENANT_KEY), "").await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
    let document = json_body(response).await;
    let field = |key: &str| document.get(key).and_then(Value::as_str);
    assert_eq!(
        (field("error_code"), field("detail")),
        (Some(error_code::INVALID_REQUEST.as_str()), Some(expected)),
        "{path}"
    );
}

async fn assert_accepted(router: &Router, path: &str) {
    let response = send(router, Method::GET, path, Some(TENANT_KEY), "").await;
    assert_eq!(
        response.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "{path}: an accepted parameter reaches the store"
    );
    assert_eq!(detail_of(response).await, DETAIL_UNAVAILABLE, "{path}");
}

/// Every invalid query parameter, exclusion, and precedence check answers 400 on both listings.
#[tokio::test]
async fn events_query_refusals_and_precedence_return_bad_request() -> af_core::error::Result<()> {
    let router = router();
    let minted = Cursor::after(FROZEN, &Uuid7::parse(CURSOR_EVENT)?).encode();

    for &(suffix, expected) in WORKSPACE_REFUSALS {
        assert_refused(&router, &workspace_history(suffix), expected).await;
    }
    let cursor_and_since = format!("?cursor={minted}&since=2h");
    assert_refused(
        &router,
        &workspace_history(&cursor_and_since),
        DETAIL_WINDOW_AMBIGUOUS,
    )
    .await;

    for &(suffix, expected) in SHARED_REFUSALS {
        assert_refused(&router, &fleet_history(suffix), expected).await;
        assert_refused(&router, &workspace_history(suffix), expected).await;
    }
    Ok(())
}

/// Every accepted query parameter reaches the store and reports the unreachable database as 503.
#[tokio::test]
async fn events_valid_queries_reach_the_store_and_answer_503() -> af_core::error::Result<()> {
    let router = router();
    let minted = Cursor::after(FROZEN, &Uuid7::parse(CURSOR_EVENT)?).encode();

    for &suffix in WORKSPACE_ACCEPTED {
        assert_accepted(&router, &workspace_history(suffix)).await;
    }
    for suffix in [format!("?cursor={minted}"), format!("?fleet_id={FLEET}")] {
        assert_accepted(&router, &workspace_history(&suffix)).await;
    }
    // Per-fleet listing ignores `fleet_id` in the query string rather than validating it.
    assert_accepted(&router, &fleet_history("?fleet_id=not-a-uuid")).await;
    Ok(())
}
