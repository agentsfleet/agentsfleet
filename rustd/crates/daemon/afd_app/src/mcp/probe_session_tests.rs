//! A server whose tools come in many pages, one long reply, or without end.

use std::time::Duration;

use af_core::error_code;
use axum::routing::post;
use axum::{Json, Router};
use serde_json::{Value, json};

use crate::Result;
use crate::mcp::{AuthKind, HttpMcpProbe, McpProbe as _, ProbeTarget, ProbedTool};

type TestResult = std::result::Result<(), Box<dyn std::error::Error>>;

/// How many `tools/list` pages [`many_pages`] serves, one tool on each.
const PAGES: u64 = 300;

/// Answers the handshake, and `listed(cursor)` for each page of tools.
fn reply(call: &Value, listed: impl Fn(u64) -> Value) -> Json<Value> {
    let result = match call.get("method").and_then(Value::as_str) {
        Some("initialize") => json!({"protocolVersion": "2025-03-26"}),
        Some("tools/list") => listed(
            call.pointer("/params/cursor")
                .and_then(Value::as_str)
                .and_then(|cursor| cursor.parse().ok())
                .unwrap_or_default(),
        ),
        _ => Value::Null,
    };
    Json(json!({"jsonrpc": "2.0", "id": call.get("id"), "result": result}))
}

async fn many_pages(Json(call): Json<Value>) -> Json<Value> {
    reply(&call, |page| {
        let tools = json!([{"name": format!("tool-{page}")}]);
        if page + 1 < PAGES {
            json!({"tools": tools, "nextCursor": (page + 1).to_string()})
        } else {
            json!({"tools": tools})
        }
    })
}

/// One tool described in `mebibytes` of text.
fn described(call: &Value, mebibytes: usize) -> Json<Value> {
    reply(
        call,
        |_page| json!({"tools": [{"name": "search", "description": "d".repeat(mebibytes << 20)}]}),
    )
}

/// The tools a loopback server on `path` of the routes above advertises.
async fn probed(path: &str) -> std::result::Result<Result<Vec<ProbedTool>>, std::io::Error> {
    let app = Router::new()
        .route("/pages", post(many_pages))
        .route(
            "/long",
            post(async |Json(call): Json<Value>| described(&call, 5)),
        )
        .route(
            "/endless",
            post(async |Json(call): Json<Value>| described(&call, 33)),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}/{path}", listener.local_addr()?);
    let server = tokio::spawn(axum::serve(listener, app).into_future());
    let wait = Duration::from_secs(30);
    #[expect(
        clippy::disallowed_methods,
        reason = "loopback test client reaches only the mock MCP server"
    )]
    let client = reqwest::Client::builder()
        .no_proxy()
        .build()
        .map_err(std::io::Error::other)?;
    let answer = HttpMcpProbe::for_loopback_test(client, wait)
        .probe(&ProbeTarget {
            endpoint_url: &url,
            auth_kind: AuthKind::None,
            auth_header: None,
            secret_token: None,
        })
        .await;
    server.abort();
    Ok(answer)
}

// Value: protects=a server with many tools can be registered; fails_when=its
// list ends at some count of pages; seam=the probe over a loopback server.
#[tokio::test]
async fn every_page_of_a_long_tool_list_is_read() -> TestResult {
    let tools = probed("pages").await??;
    assert_eq!(tools.len(), 300);
    assert_eq!(
        tools.last().map(|tool| tool.name.as_str()),
        Some("tool-299")
    );
    Ok(())
}

// Value: protects=a server whose tools a run could be offered can be
// registered; fails_when=its reply is refused below the runner's own message;
// seam=as above.
#[tokio::test]
async fn a_reply_is_read_up_to_one_runner_message() -> TestResult {
    let tools = probed("long").await??;
    assert_eq!(
        tools.first().map(|tool| tool.description.len()),
        Some(5 << 20)
    );

    let refused = probed("endless").await?.err().ok_or("33 MiB was read")?;
    assert_eq!(refused.code(), error_code::MCP_PROBE_FAILED);
    assert_eq!(refused.detail(), "MCP server sent more than 32 MiB");
    Ok(())
}
