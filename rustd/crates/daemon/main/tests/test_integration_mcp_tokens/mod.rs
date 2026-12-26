//! Which tokens the MCP server admits, over a live daemon: real signatures from
//! two identity providers, and what an app is told when it is refused.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration proofs fail loudly on unmet preconditions"
)]

mod admission;
mod rauthy;
mod refusals;

use axum::http::StatusCode;
use axum::http::header::{ACCEPT, HOST, WWW_AUTHENTICATE};
use serde_json::{Value, json};

use crate::test_integration_cli_oauth_and_vault::mock_clerk;
use crate::test_integration_cli_oauth_and_vault::sign_in::Harness;

/// The MCP server's public address, which a token for it names as `aud`.
const RESOURCE: &str = "https://mcp.fixture.test/mcp";

/// The setting that turns the server on.
const SERVED: (&str, &str) = ("MCP_RESOURCE_URL", RESOURCE);

/// Both scopes an app can be granted.
const BOTH_SCOPES: &str = "fleet:read fleet:write";

/// A token the stand-in for Clerk signs for the harness's person, issued for
/// `audience`. `further` adds claims to it.
fn token(daemon: &Harness, audience: &Value, further: &Value) -> String {
    let mut claims = json!({
        "iss": daemon.provider,
        "sub": daemon.subject,
        "aud": audience,
        "exp": af_core::clock::now().as_second() + 300,
    });
    if let (Some(claims), Some(further)) = (claims.as_object_mut(), further.as_object()) {
        claims.extend(further.clone());
    }
    mock_clerk::sign_jwt(&claims)
}

/// `GET path` on the MCP server's own host.
async fn get(daemon: &Harness, path: &str) -> reqwest::Response {
    daemon
        .client
        .get(format!("{}{path}", daemon.base))
        .header(HOST, "mcp.fixture.test")
        .send()
        .await
        .expect("the daemon answers")
}

/// Runs the `list_fleets` tool in the person's workspace, as an app would.
async fn list_fleets(daemon: &Harness, token: Option<&str>) -> reqwest::Response {
    let request = daemon
        .client
        .post(format!("{}/mcp", daemon.base))
        .header(HOST, "mcp.fixture.test")
        .header(ACCEPT, "application/json, text/event-stream")
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": {
                "name": "list_fleets",
                "arguments": { "workspace_id": daemon.workspace.as_str() },
            },
        }));
    let request = match token {
        Some(token) => request.bearer_auth(token),
        None => request,
    };
    request.send().await.expect("the daemon answers")
}

/// The identifiers of the fleets a [`list_fleets`] answer carries.
async fn fleets_in(response: reqwest::Response) -> Vec<String> {
    let answered: Value = response.json().await.expect("a JSON-RPC answer");
    let page: Value = answered
        .pointer("/result/content/0/text")
        .and_then(Value::as_str)
        .and_then(|body| serde_json::from_str(body).ok())
        .expect("the route's page");
    page.get("items")
        .and_then(Value::as_array)
        .expect("a page of fleets")
        .iter()
        .filter_map(|fleet| fleet.get("id").and_then(Value::as_str))
        .map(str::to_owned)
        .collect()
}

/// A refusal's status, registry code and sign-in challenge.
async fn refusal(response: reqwest::Response) -> (StatusCode, String, Option<String>) {
    let status = response.status();
    let challenge = response
        .headers()
        .get(WWW_AUTHENTICATE)
        .map(|value| value.to_str().expect("a printable challenge").to_owned());
    let problem: Value = response.json().await.expect("a problem document");
    let code = problem.get("error_code").and_then(Value::as_str);
    (status, code.expect("a registry code").to_owned(), challenge)
}
