//! Which requests get to a tool, and which tools a person is offered.

use af_core::error_code;
use afd_auth::scope::{Scope, ScopeSet};
use axum::Router;
use http::header::ORIGIN;
use http::{HeaderName, Method, StatusCode};
use serde_json::{Value, json};

use super::app;
use crate::harness::app::{MCP_HOST, call, offered, run};
use crate::harness::{code_of, error_code, exchange, items, json_body, send, text};
use crate::integration_workspace_members::fixture::{Members, owner_scopes};

const READER: ScopeSet = ScopeSet::from_scopes(&[Scope::FleetRead]);

const WORKSPACES: &str = "/v1/tenants/me/workspaces";

/// A message to John's fleet, as a tool takes it.
fn message(members: &Members) -> Value {
    json!({
        "workspace_id": members.john.workspace.as_str(),
        "fleet_id": members.fleet.as_str(),
        "request_body": { "message": "ship the next change" },
    })
}

/// `method` as an app on the newest protocol calls it: with no handshake, so
/// each request says what it speaks.
async fn newest(router: &Router, method: &str) -> Value {
    const VERSION: &str = "2026-07-28";
    let about = json!({ "_meta": {
        "io.modelcontextprotocol/protocolVersion": VERSION,
        "io.modelcontextprotocol/clientInfo": { "name": "fixture", "version": "1" },
        "io.modelcontextprotocol/clientCapabilities": {},
    }});
    let headers = [
        (HeaderName::from_static("mcp-protocol-version"), VERSION),
        (HeaderName::from_static("mcp-method"), method),
    ];
    json_body(call(router, MCP_HOST, method, about, &headers).await).await
}

/// The API's own host, and a page in a browser, each with a good token.
#[tokio::test]
async fn a_foreign_host_or_origin_is_refused() {
    let members = Members::create().await;
    let router = app(&members, &members.john, owner_scopes()).await;
    let send = || json!({ "name": "post_fleet_message", "arguments": message(&members) });

    let api_host = call(&router, "api.fixture.test", "tools/call", send(), &[]).await;
    let origin = [(ORIGIN, "https://evil.example")];
    let page = call(&router, MCP_HOST, "tools/call", send(), &origin).await;

    assert_eq!(api_host.status(), StatusCode::FORBIDDEN, "the API's host");
    assert_eq!(page.status(), StatusCode::FORBIDDEN, "a browser page");
    assert!(members.admitted_actors().await.is_empty(), "no tool ran");
    members.cleanup().await;
}

/// An app's requests may each land on another replica.
#[tokio::test]
async fn two_daemons_answer_one_conversation() {
    let members = Members::create().await;
    let one = app(&members, &members.john, owner_scopes()).await;
    let other = app(&members, &members.john, owner_scopes()).await;

    let hello = json!({
        "protocolVersion": "2025-06-18",
        "capabilities": {},
        "clientInfo": { "name": "fixture", "version": "1" },
    });
    let opened = call(&one, MCP_HOST, "initialize", hello, &[]).await;
    assert_eq!(opened.status(), StatusCode::OK);
    assert!(
        !opened.headers().contains_key("mcp-session-id"),
        "a session would tie the app to one replica"
    );
    let listed = newest(&one, "tools/list").await;
    assert_eq!(
        listed.pointer("/result/cacheScope"),
        Some(&json!("private")),
        "a tool list is one person's: {listed}"
    );
    let (refused, body) = run(&other, "list_tenant_workspaces", &json!({})).await;

    assert!(!refused, "{body}");
    assert_eq!(items(&body).len(), 1, "{body}");
    members.cleanup().await;
}

/// A person who can only read is offered no way to send, and naming the tool
/// anyway meets the route's own refusal.
#[tokio::test]
async fn a_read_only_person_is_not_offered_send() {
    let members = Members::create().await;
    let router = app(&members, &members.john, READER).await;

    let tools = offered(&router).await;
    let mut names: Vec<_> = tools.iter().filter_map(|tool| text(tool, "name")).collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [
            "get_fleet_turn",
            "list_fleet_turns",
            "list_fleets",
            "list_tenant_workspaces",
        ]
    );
    let (refused, body) = run(&router, "post_fleet_message", &message(&members)).await;
    assert!(refused, "{body}");
    assert_eq!(
        error_code(&body),
        Some(error_code::AUTH_INSUFFICIENT_SCOPE.as_str())
    );
    assert!(
        members.admitted_actors().await.is_empty(),
        "nothing was sent"
    );
    members.cleanup().await;
}

/// On the route itself: reading fleets is enough to list workspaces, and lists
/// only the accounts the person belongs to.
#[tokio::test]
async fn a_fleet_reader_lists_only_their_workspaces() {
    let members = Members::create().await;
    let bob = &members.bob;
    let token = Some(bob.token.as_str());

    let reader = members.router(bob, READER);
    let (status, page) = exchange(&reader, Method::GET, WORKSPACES, token, "").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let mut listed: Vec<_> = items(&page)
        .iter()
        .filter_map(|row| text(row, "id"))
        .collect();
    let mut joined = [members.john.workspace.as_str(), bob.workspace.as_str()];
    listed.sort_unstable();
    joined.sort_unstable();
    assert_eq!(listed, joined, "his own and John's, never the stranger's");

    let without = members.router(bob, ScopeSet::from_scopes(&[Scope::BillingRead]));
    let refused = send(&without, Method::GET, WORKSPACES, token, "").await;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        code_of(refused).await,
        error_code::AUTH_INSUFFICIENT_SCOPE.as_str()
    );
    members.cleanup().await;
}
