//! Arguments stay in the place their operation gives them.

use std::collections::BTreeSet;
use std::sync::Arc;

use http::Method;
use rmcp::model::{JsonObject, Tool};
use serde_json::{Value, json};

use super::request;
use crate::mcp::catalogue::Operation;
use crate::route::{FleetRoute, Route};

/// A tool over `route` taking `inputs`.
fn operation(route: Route, method: Method, inputs: &[&str]) -> Operation {
    let properties: serde_json::Map<String, Value> = inputs
        .iter()
        .map(|name| ((*name).to_owned(), json!({})))
        .collect();
    let mut schema = JsonObject::new();
    schema.insert("properties".to_owned(), Value::Object(properties));
    Operation {
        method,
        route,
        tool: Tool::new("fixture", "A fixture tool", Arc::new(schema)),
    }
}

fn read_turns() -> Operation {
    operation(
        Route::Fleet(FleetRoute::Turns),
        Method::GET,
        &["workspace_id", "fleet_id", "actor", "limit"],
    )
}

fn arguments(value: Value) -> JsonObject {
    match value {
        Value::Object(fields) => fields,
        _ => JsonObject::new(),
    }
}

#[test]
fn an_argument_cannot_leave_its_segment() {
    let built = request(
        &read_turns(),
        arguments(json!({"workspace_id": "x/../../users", "fleet_id": "a?b#c%2F"})),
    )
    .map(|request| request.uri().to_string());

    assert_eq!(
        built.as_deref(),
        Ok("/v1/workspaces/x%2F..%2F..%2Fusers/fleets/a%3Fb%23c%252F/turns")
    );
}

#[test]
fn a_query_value_cannot_add_another() {
    let built = request(
        &read_turns(),
        arguments(json!({
            "workspace_id": "w", "fleet_id": "f", "actor": "a&limit=9", "limit": 5
        })),
    )
    .map(|request| {
        let query = request.uri().query().unwrap_or_default();
        query.split('&').map(str::to_owned).collect::<BTreeSet<_>>()
    });

    let expected = ["actor=a%26limit%3D9", "limit=5"].map(str::to_owned);
    assert_eq!(built, Ok(BTreeSet::from(expected)));
}

#[test]
fn a_missing_an_empty_and_an_unknown_input_are_each_named() {
    for (given, expected) in [
        (json!({"workspace_id": "w"}), "fleet_id is required"),
        (
            json!({"workspace_id": "w", "fleet_id": ""}),
            "fleet_id is required",
        ),
        (
            json!({"workspace_id": "w", "fleet_id": null}),
            "fleet_id is required",
        ),
        (
            json!({"workspace_id": "w", "fleet_id": "f", "tenant_id": "t"}),
            "tenant_id is not an input of this tool",
        ),
        (
            json!({"workspace_id": ["w"], "fleet_id": "f"}),
            "workspace_id must be a string, a number or a boolean",
        ),
    ] {
        let refused = request(&read_turns(), arguments(given.clone())).err();
        assert_eq!(refused.as_deref(), Some(expected), "{given}");
    }
}

/// `http` refuses an address of 64 KiB.
#[test]
fn inputs_too_long_for_an_address_are_refused() {
    let given = json!({ "workspace_id": "w", "fleet_id": "f", "actor": "a".repeat(65_535) });
    assert_eq!(
        request(&read_turns(), arguments(given)).err().as_deref(),
        Some("The inputs are too long for a request")
    );
}

#[tokio::test]
async fn a_body_is_sent_as_json_and_only_where_one_is_given() {
    let send = operation(
        Route::Fleet(FleetRoute::Messages),
        Method::POST,
        &["workspace_id", "fleet_id", "request_body"],
    );
    let built = request(
        &send,
        arguments(json!({
            "workspace_id": "w", "fleet_id": "f", "request_body": {"message": "wake up"}
        })),
    );
    let Ok(built) = built else {
        unreachable!("every input is given");
    };
    assert_eq!(built.method(), Method::POST);
    assert_eq!(built.uri().query(), None);
    assert_eq!(
        built.headers().get(http::header::CONTENT_TYPE),
        Some(&http::HeaderValue::from_static("application/json"))
    );
    let body = axum::body::to_bytes(built.into_body(), usize::MAX).await;
    assert_eq!(
        body.ok().as_deref(),
        Some(br#"{"message":"wake up"}"#.as_slice())
    );
}
