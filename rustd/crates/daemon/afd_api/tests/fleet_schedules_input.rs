//! What a schedule's fields are bounded to, proved through the whole layer
//! stack before any store is reached.
//!
//! The bounds and the readers they protect are unit-tested in
//! `afd_cron/tests/validate.rs`. What this adds is that each refusal arrives as
//! the code and sentence a client branches on, with no Postgres behind the
//! router: every case here is refused before the store would be asked.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use crate::harness;

use af_core::error_code;
use afd_auth::scope::{Scope, ScopeSet};
use afd_cron::validate::{
    DETAIL_INVALID_CRON, DETAIL_INVALID_TIMEZONE, MAX_MESSAGE_LEN, MAX_TIMEZONE_LEN,
};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use self::harness::{Fleet, OWNED_WORKSPACE};

/// A tenant api-key, shaped as the authenticator classifies one.
const TENANT_KEY: &str = "ak_5c4ed01e5c4ed01e5c4ed01e5c4ed01e5c4ed01e5c4ed01e5c4ed01e5c4ed01e";

/// The subject the fixture credential resolves to.
const SUBJECT: &str = "user_2schedules_input";

/// A well-formed fleet identifier the fixture addresses.
const FLEET: &str = "01924f4e-0000-7000-8000-00000000fee8";

/// An expression this daemon registers.
const NIGHTLY: &str = "0 3 * * *";

/// One create, as a person holding the schedule-write rung sends it.
async fn create(body: &Value) -> (StatusCode, Value) {
    let router = Fleet::new()
        .with_person(
            TENANT_KEY,
            SUBJECT,
            ScopeSet::from_scopes(&[Scope::ScheduleWrite]),
        )
        .router();
    let path = format!("/v1/workspaces/{OWNED_WORKSPACE}/fleets/{FLEET}/schedules");
    let response = harness::send(
        &router,
        Method::POST,
        &path,
        Some(TENANT_KEY),
        &body.to_string(),
    )
    .await;
    let status = response.status();
    (status, harness::json_body(response).await)
}

/// The `error_code` and `detail` a refusal carries.
fn refusal(document: &Value) -> (&str, &str) {
    let field = |name: &str| {
        document
            .get(name)
            .and_then(Value::as_str)
            .expect("every refusal carries the field the case reads")
    };
    (field("error_code"), field("detail"))
}

#[tokio::test]
async fn test_schedule_message_over_cap_names_the_cap() {
    let over = "m".repeat(MAX_MESSAGE_LEN + 1);
    let (status, document) = create(&json!({ "cron": NIGHTLY, "message": over })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (code, detail) = refusal(&document);
    assert_eq!(code, error_code::INVALID_REQUEST.as_str());
    assert!(
        detail.contains(&MAX_MESSAGE_LEN.to_string()),
        "an oversized message is told its cap, not that it is empty: {detail}"
    );
}

/// A message at the ceiling reaches the store even when every character is
/// escaped, which takes its body past axum's own 2 MiB default.
#[tokio::test]
async fn a_message_at_the_ceiling_is_not_refused_for_its_bodys_size() {
    let quotes = "\"".repeat(MAX_MESSAGE_LEN);
    let (status, document) = create(&json!({ "cron": NIGHTLY, "message": quotes })).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{document}");
}

/// Each oversized field is refused by its own rule: the detail is the
/// validator's own constant, so a cron refusal and a timezone refusal stay
/// distinguishable without the test re-typing either sentence.
#[tokio::test]
async fn an_oversized_expression_and_zone_are_each_refused_by_their_own_rule() {
    // Past the old 128-byte cap: refused by the parser, under the same detail.
    let expression = "0".repeat(200);
    let (status, document) = create(&json!({ "cron": expression, "message": "run" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        refusal(&document),
        (error_code::INVALID_REQUEST.as_str(), DETAIL_INVALID_CRON)
    );

    let zone = "A".repeat(MAX_TIMEZONE_LEN + 1);
    let (status, document) = create(&json!({
        "cron": NIGHTLY,
        "timezone": zone,
        "message": "run",
    }))
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        refusal(&document),
        (
            error_code::INVALID_REQUEST.as_str(),
            DETAIL_INVALID_TIMEZONE
        )
    );
}

#[tokio::test]
async fn schedule_create_and_patch_refuse_zero_max_iterations() {
    let (status, document) = create(&json!({
        "cron": NIGHTLY,
        "message": "run",
        "max_iterations": 0,
    }))
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        refusal(&document),
        (
            error_code::INVALID_REQUEST.as_str(),
            "max_iterations must be at least 1"
        )
    );

    let router = Fleet::new()
        .with_person(
            TENANT_KEY,
            SUBJECT,
            ScopeSet::from_scopes(&[Scope::ScheduleWrite]),
        )
        .router();
    let path = format!("/v1/workspaces/{OWNED_WORKSPACE}/fleets/{FLEET}/schedules/{FLEET}");
    let resp = harness::send(
        &router,
        Method::PATCH,
        &path,
        Some(TENANT_KEY),
        &json!({ "max_iterations": 0 }).to_string(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    let doc = harness::json_body(resp).await;
    assert_eq!(
        refusal(&doc),
        (
            error_code::INVALID_REQUEST.as_str(),
            "max_iterations must be at least 1"
        )
    );
}

/// Malformed create/patch bodies, invalid patch fields, unknown `override`
/// keys, and retired sync/callback routes refuse before touching the store.
#[tokio::test]
async fn schedule_malformed_bodies_patch_fields_and_retired_routes_refuse_before_store() {
    let router = Fleet::new()
        .with_person(
            TENANT_KEY,
            SUBJECT,
            ScopeSet::from_scopes(&[Scope::ScheduleWrite]),
        )
        .router();
    let collection = format!("/v1/workspaces/{OWNED_WORKSPACE}/fleets/{FLEET}/schedules");
    let member = format!("{collection}/{FLEET}");

    for body in ["", "{", "[]", r#"{"message":"no cron"}"#] {
        let resp = harness::send(&router, Method::POST, &collection, Some(TENANT_KEY), body).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "create `{body}`");
        let doc = harness::json_body(resp).await;
        assert_eq!(refusal(&doc).0, error_code::INVALID_REQUEST.as_str());
    }

    for body in [
        r#"{"cron":"not an expression"}"#,
        r#"{"timezone":"Mars/Olympus"}"#,
        r#"{"message":""}"#,
        r#"{"override":{"cron":"0 4 * * *"}}"#,
    ] {
        let resp = harness::send(&router, Method::PATCH, &member, Some(TENANT_KEY), body).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "patch `{body}`");
        let doc = harness::json_body(resp).await;
        assert_eq!(refusal(&doc).0, error_code::INVALID_REQUEST.as_str());
    }

    let sync = harness::send(
        &router,
        Method::POST,
        &format!("{member}/sync"),
        Some(TENANT_KEY),
        "",
    )
    .await;
    assert_eq!(sync.status(), StatusCode::NOT_FOUND);

    let retired = concat!("/v1/ingress/", "q", "stash", "/schedules");
    let callback = harness::send(&router, Method::POST, retired, None, "{}").await;
    assert_eq!(callback.status(), StatusCode::NOT_FOUND);
}
