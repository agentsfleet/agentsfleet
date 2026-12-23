//! What calling a tool does, short of a database: only a marked operation is
//! one, and the call is recorded as the route it runs through.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::test_util::trace::{Capture, CapturedEvent};
use af_observability::{Telemetry, semconv};
use afd_auth::scope::{Scope, ScopeSet};
use axum::Router;
use serde_json::{Value, json};

use crate::harness::app::{BOTH_SCOPES, MCP_HOST, answer, call};
use crate::harness::{Fleet, json_body, text};

/// The daemon as the app of a person who may do anything to a fleet reaches it.
fn fleet() -> Fleet {
    let operator = ScopeSet::from_scopes(&[Scope::FleetAdmin]);
    Fleet::new().with_app("user_2mcptools", BOTH_SCOPES, operator)
}

fn router() -> Router {
    fleet().router()
}

/// `create_fleet` shares its path with a tool, so only the file keeps it out.
#[tokio::test]
async fn an_unmarked_operation_is_not_a_tool() {
    let router = router();
    for operation in ["create_fleet", "delete_fleet"] {
        let params = json!({ "name": operation, "arguments": {} });
        let answered = answer(&router, "tools/call", params).await;
        assert_eq!(
            answered.pointer("/error/message").and_then(Value::as_str),
            Some("Unknown tool"),
            "{operation}: {answered}"
        );
    }
}

/// A call refused before any route saw it leaves a line, with nothing the app
/// wrote in it.
#[tokio::test]
async fn a_call_no_route_saw_is_logged_without_the_apps_words() {
    let capture = Capture::install();
    let router = router();
    for (tool, reason, named) in [
        ("the app's own words", "unknown_tool", None),
        ("list_fleets", "unusable_input", Some("list_fleets")),
    ] {
        let params = json!({ "name": tool, "arguments": { "the app's own words": 1 } });
        let response = call(&router, MCP_HOST, "tools/call", params, &[]).await;
        let sent_as = response.headers().get("x-request-id").cloned();
        let ours = |event: &CapturedEvent| event.field("event") == Some("mcp_tool_call_refused");
        let event = capture.events().into_iter().rfind(ours).expect("a line");
        assert_eq!(event.field("reason"), Some(reason));
        assert_eq!(event.field("tool"), named);
        assert_eq!(
            event.field("request_id"),
            sent_as.as_ref().and_then(|id| id.to_str().ok()),
            "the line names the request its response names"
        );
        assert!(!format!("{event:?}").contains("own words"), "{event:?}");
    }
}

/// A model can put its own call right only when told what was wrong with it.
#[tokio::test]
async fn a_call_short_of_an_input_says_which() {
    let params = json!({ "name": "list_fleets", "arguments": {} });
    let answered = answer(&router(), "tools/call", params).await;
    let result = answered.get("result").expect("a tool result");
    assert_eq!(result.get("isError"), Some(&json!(true)), "{result}");
    assert_eq!(
        result.pointer("/content/0/text"),
        Some(&json!("workspace_id is required"))
    );
}

/// The harness has no database, so the route answers its outage. That refusal
/// is recorded as the route's, and names the request the app itself sent.
#[tokio::test]
async fn a_tool_call_is_recorded_as_its_route() {
    let (fleet, reported) = fleet().with_recorded_analytics();
    let router = fleet.router();
    let capture = Capture::install();

    let params = json!({ "name": "list_tenant_workspaces", "arguments": {} });
    let response = call(&router, MCP_HOST, "tools/call", params, &[]).await;
    let sent_as = response
        .headers()
        .get("x-request-id")
        .and_then(|id| id.to_str().ok())
        .expect("every response names its request")
        .to_owned();
    let answered = json_body(response).await;

    let refusal: Value = answered
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .and_then(|body| serde_json::from_str(body).ok())
        .expect("the route's refusal");
    assert_eq!(text(&refusal, "request_id"), Some(sent_as.as_str()));

    let events: Vec<_> = reported.events().iter().map(Telemetry::name).collect();
    assert_eq!(events, ["api_error"], "the refusal is reported once");

    let spans = capture.spans();
    let recorded: Vec<_> = spans
        .iter()
        .filter(|span| span.name == "http.server.request")
        .map(|span| {
            (
                span.field(semconv::ATTR_HTTP_REQUEST_METHOD),
                span.field(semconv::ATTR_HTTP_ROUTE),
                span.field(semconv::ATTR_HTTP_RESPONSE_STATUS_CODE),
            )
        })
        .collect();
    assert_eq!(
        recorded,
        [
            (Some("POST"), Some("/mcp"), Some("200")),
            (Some("GET"), Some("/v1/tenants/me/workspaces"), Some("503")),
        ]
    );
}
