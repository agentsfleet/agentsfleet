//! What a steer body must carry before reaching the store.

use af_core::error_code;
use afd_auth::scope::{Scope, ScopeSet};
use axum::Router;
use http::{Method, StatusCode};

use crate::harness::{Fleet, OWNED_WORKSPACE, code_of, field_of, send};

const TENANT_KEY: &str = "ak_deadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeefdeadbeef";
const SUBJECT: &str = "user_2messages";
const FLEET: &str = "01924f4e-0000-7000-8000-00000000fee7";
const FLEET_WRITE: ScopeSet = ScopeSet::from_scopes(&[Scope::FleetWrite]);

const MAX_MESSAGE_CHARS: usize = 1_048_576;
const MAX_OPERATION_ID_BYTES: usize = 2631;

const OPERATION_ID_DETAIL: &str = "operation_id, when sent, must be 1 to 2631 bytes with no NUL character; omit it to send without retry protection";
const UPLOAD_IDS_DETAIL: &str =
    "upload_ids must contain valid UUIDv7 upload identifiers belonging to this fleet";
const MESSAGE_NUL_DETAIL: &str = "Message cannot contain a null character";
const MESSAGE_CEILING_DETAIL: &str = "Input exceeds the maximum length of 1,048,576 characters.";

fn router_and_path() -> (Router, String) {
    let router = Fleet::new()
        .with_person(TENANT_KEY, SUBJECT, FLEET_WRITE)
        .router();
    let path = format!("/v1/workspaces/{OWNED_WORKSPACE}/fleets/{FLEET}/messages");
    (router, path)
}

fn steer_of(message: &str) -> String {
    serde_json::json!({ "message": message }).to_string()
}

fn steer_with(operation_id: &str, message: &str) -> String {
    serde_json::json!({ "message": message, "operation_id": operation_id }).to_string()
}

fn detail_refusal_cases() -> Vec<(String, &'static str)> {
    let over_op = "o".repeat(MAX_OPERATION_ID_BYTES + 1);
    vec![
        (String::new(), "request body required"),
        (steer_of(""), "Message cannot be empty"),
        (steer_with("", "ship it"), OPERATION_ID_DETAIL),
        (steer_with("", ""), OPERATION_ID_DETAIL),
        (steer_with(&over_op, "ship it"), OPERATION_ID_DETAIL),
        (steer_with(&over_op, ""), OPERATION_ID_DETAIL),
        (steer_with("op\u{0}1", "ship it"), OPERATION_ID_DETAIL),
        (steer_of("ship\u{0}it"), MESSAGE_NUL_DETAIL),
        (
            steer_of(&"a".repeat(MAX_MESSAGE_CHARS + 1)),
            MESSAGE_CEILING_DETAIL,
        ),
        (
            serde_json::json!({ "message": "retry", "upload_ids": ["not-a-uuidv7"] }).to_string(),
            UPLOAD_IDS_DETAIL,
        ),
    ]
}

/// Malformed JSON, unknown fields, bad operation ids, NULs, and over-ceiling messages answer 400.
#[tokio::test]
async fn steer_body_refusals_and_precedence_return_bad_request() {
    let (router, path) = router_and_path();
    let inline_images = serde_json::json!({
        "message": "What colour is this?",
        "images": [{"media_type": "image/png", "data": "AA=="}],
    })
    .to_string();

    for body in [
        "{",
        "null",
        "[]",
        r#""ship it""#,
        "{}",
        r#"{"message":7}"#,
        inline_images.as_str(),
    ] {
        let resp = send(&router, Method::POST, &path, Some(TENANT_KEY), body).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{body}");
        assert_eq!(
            code_of(resp).await,
            error_code::INVALID_REQUEST.as_str(),
            "{body}"
        );
    }

    for (body, expected_detail) in detail_refusal_cases() {
        let resp = send(&router, Method::POST, &path, Some(TENANT_KEY), &body).await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
        assert_eq!(field_of(resp, "detail").await, expected_detail);
    }
}

/// Well-formed messages up to the decoded character ceiling reach the store and answer 503.
#[tokio::test]
async fn steer_valid_bodies_reach_the_store_and_answer_503() {
    let (router, path) = router_and_path();
    let max_text = "a".repeat(MAX_MESSAGE_CHARS);
    let escaped_newlines = "\n".repeat(MAX_MESSAGE_CHARS / 2 + 1);

    for message in [
        "ship it",
        "line one\nline \"two\"",
        "an emoji lands here \u{2728}",
        max_text.as_str(),
        escaped_newlines.as_str(),
    ] {
        let body = steer_of(message);
        let resp = send(&router, Method::POST, &path, Some(TENANT_KEY), &body).await;
        assert_eq!(
            resp.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "a valid steer must reach the store"
        );
        assert_eq!(
            code_of(resp).await,
            error_code::INTERNAL_DB_UNAVAILABLE.as_str(),
            "the refusal is the datastore's"
        );
    }

    let retry_with_upload_ids = serde_json::json!({
        "message": "",
        "upload_ids": ["019a0000-0000-7000-8000-000000000001"],
    })
    .to_string();
    let resp = send(
        &router,
        Method::POST,
        &path,
        Some(TENANT_KEY),
        &retry_with_upload_ids,
    )
    .await;
    assert_eq!(
        resp.status(),
        StatusCode::SERVICE_UNAVAILABLE,
        "a valid upload_ids steer must reach the store"
    );
    assert_eq!(
        code_of(resp).await,
        error_code::INTERNAL_DB_UNAVAILABLE.as_str(),
        "the refusal is the datastore's"
    );
}
