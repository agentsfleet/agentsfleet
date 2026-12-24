//! What an AI app sends the MCP server: JSON-RPC over one HTTP request.

use axum::Router;
use axum::response::Response;
use http::header::{ACCEPT, CONTENT_TYPE, HOST};
use http::{HeaderName, Method, StatusCode};
use serde_json::{Value, json};

use super::{json_body, send_with_headers};

/// The app's token. The harness reads any bearer as the app it was built for.
const TOKEN: &str = "fixture-app-token";

/// The host of [`super::FIXTURE_MCP_RESOURCE`].
pub(crate) const MCP_HOST: &str = "mcp.fixture.test";

/// Both scopes an app can be granted.
pub(crate) const BOTH_SCOPES: &str = "fleet:read fleet:write";

/// One JSON-RPC call to `host`, with any further headers.
pub(crate) async fn call(
    router: &Router,
    host: &str,
    method: &str,
    params: Value,
    further: &[(HeaderName, &str)],
) -> Response {
    let message = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
    let mut headers = vec![
        (HOST, host),
        (CONTENT_TYPE, "application/json"),
        (ACCEPT, "application/json, text/event-stream"),
    ];
    headers.extend_from_slice(further);
    send_with_headers(
        router,
        Method::POST,
        afd_http::route::MCP_PATH,
        Some(TOKEN),
        &message.to_string(),
        &headers,
    )
    .await
}

/// The JSON-RPC message a call to the server's own host is answered with.
pub(crate) async fn answer(router: &Router, method: &str, params: Value) -> Value {
    let response = call(router, MCP_HOST, method, params, &[]).await;
    assert_eq!(response.status(), StatusCode::OK, "{method} is answered");
    json_body(response).await
}

/// The tools the app is offered.
pub(crate) async fn offered(router: &Router) -> Vec<Value> {
    let listed = answer(router, "tools/list", json!({})).await;
    let tools = listed.pointer("/result/tools").and_then(Value::as_array);
    tools.expect("a tool list").clone()
}

/// Runs a tool: whether it was refused, and the body its route answered with.
pub(crate) async fn run(router: &Router, tool: &str, arguments: &Value) -> (bool, Value) {
    let params = json!({ "name": tool, "arguments": arguments });
    let answered = answer(router, "tools/call", params).await;
    let result = answered.get("result").expect("a tool answers a result");
    let refused = result.get("isError") == Some(&Value::Bool(true));
    let body = result
        .pointer("/content/0/text")
        .and_then(Value::as_str)
        .expect("a tool's answer is text");
    let body = serde_json::from_str(body).expect("the route's body is JSON");
    (refused, body)
}
