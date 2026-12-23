//! What each tool answers, against the route it is.

use af_core::error_code;
use af_core::id::Uuid7;
use afd_db::test_util::{SEEDED_TURN, TurnSeed, mint_id};
use axum::Router;
use http::{Method, StatusCode};
use serde_json::{Map, Value, json};

use super::app;
use crate::harness::app::{offered, run};
use crate::harness::{self, error_code, exchange, text};
use crate::integration_workspace_members::fixture::{Members, owner_scopes};

const MALFORMED: &str = "not-an-id";

/// Arguments that give `tool` every input it requires, in `workspace`. `None`
/// for a tool that takes no workspace.
fn aimed_at(tool: &Value, workspace: &str) -> Option<Value> {
    let required = tool.pointer("/inputSchema/required")?.as_array()?;
    let mut arguments = Map::new();
    for name in required.iter().filter_map(Value::as_str) {
        let value = match name {
            "workspace_id" => json!(workspace),
            "request_body" => json!({ "message": "ship the next change" }),
            _ => json!(mint_id().as_str()),
        };
        arguments.insert(name.to_owned(), value);
    }
    arguments
        .contains_key("workspace_id")
        .then_some(Value::Object(arguments))
}

/// Walks the tools the server offers, so that one added later is walked too.
#[tokio::test]
async fn every_workspace_tool_refuses_a_foreign_workspace() {
    let members = Members::create().await;
    let router = app(&members, &members.stranger, owner_scopes()).await;
    let unknown = mint_id();

    let mut walked = 0;
    for entry in &offered(&router).await {
        let tool = text(entry, "name").expect("a tool has a name");
        for workspace in [members.john.workspace.as_str(), unknown.as_str()] {
            let Some(arguments) = aimed_at(entry, workspace) else {
                continue;
            };
            let (refused, body) = run(&router, tool, &arguments).await;
            assert!(refused, "{tool} in {workspace}: {body}");
            assert_eq!(
                error_code(&body),
                Some(error_code::AUTH_FORBIDDEN.as_str()),
                "{tool} in {workspace}"
            );
            walked += 1;
        }
    }
    assert_eq!(walked, 8, "four tools take a workspace");
    members.cleanup().await;
}

/// One tool call, and the request that asks its route for the same thing.
struct Same {
    tool: &'static str,
    arguments: Value,
    method: Method,
    path: String,
    succeeds: bool,
}

impl Same {
    fn read(tool: &'static str, arguments: Value, path: String, succeeds: bool) -> Self {
        Self {
            tool,
            arguments,
            method: Method::GET,
            path,
            succeeds,
        }
    }
}

/// Every tool with identifiers that are good, malformed, and mixed from two
/// workspaces Bob can reach.
fn calls(members: &Members, turn: &str) -> Vec<Same> {
    let shared = members.john.workspace.as_str();
    let own = members.bob.workspace.as_str();
    let fleet = members.fleet.as_str();
    let workspaces = "/v1/tenants/me/workspaces";
    let mut calls = vec![
        Same::read(
            "list_tenant_workspaces",
            json!({}),
            workspaces.to_owned(),
            true,
        ),
        Same::read(
            "list_tenant_workspaces",
            json!({ "starting_after": MALFORMED }),
            format!("{workspaces}?starting_after={MALFORMED}"),
            false,
        ),
    ];
    for (workspace, succeeds) in [(shared, true), (MALFORMED, false)] {
        calls.push(Same::read(
            "list_fleets",
            json!({ "workspace_id": workspace }),
            format!("/v1/workspaces/{workspace}/fleets"),
            succeeds,
        ));
    }
    for (workspace, fleet, succeeds) in [
        (shared, fleet, true),
        (shared, MALFORMED, false),
        (own, fleet, false),
    ] {
        let base = format!("/v1/workspaces/{workspace}/fleets/{fleet}");
        let ids = json!({ "workspace_id": workspace, "fleet_id": fleet });
        let with = |name: &str, value: Value| {
            let mut arguments = ids.clone();
            if let Some(arguments) = arguments.as_object_mut() {
                arguments.insert(name.to_owned(), value);
            }
            arguments
        };
        calls.push(Same::read(
            "list_fleet_turns",
            ids.clone(),
            format!("{base}/turns"),
            succeeds,
        ));
        calls.push(Same::read(
            "get_fleet_turn",
            with("turn_id", json!(turn)),
            format!("{base}/turns/{turn}"),
            succeeds,
        ));
        calls.push(Same {
            tool: "post_fleet_message",
            arguments: with("request_body", json!({ "message": "and the tests" })),
            method: Method::POST,
            path: format!("{base}/messages"),
            succeeds,
        });
    }
    calls
}

/// A body without what differs between any two requests: the request's own
/// name, and what a second send of one message is given.
fn comparable(mut body: Value) -> Value {
    if let Some(fields) = body.as_object_mut() {
        for name in ["request_id", "turn_id", "replayed"] {
            fields.remove(name);
        }
    }
    body
}

/// An answered turn of John's fleet. One just sent is not readable until a
/// runner opens it.
async fn answered_turn(members: &Members) -> Uuid7 {
    let mut connection = members.database.acquire().await.expect("a connection");
    TurnSeed::new(
        &members.fleet,
        &members.john.workspace,
        &mint_id(),
        SEEDED_TURN,
    )
    .answer_text("the build is green")
    .insert(&mut *connection)
    .await
    .expect("a turn seeds")
}

/// Sends one message through the route, so that the two compared later both
/// find one waiting.
async fn send_first(router: &Router, members: &Members) {
    let (status, sent) = exchange(
        router,
        Method::POST,
        &members.thread(),
        Some(&members.bob.token),
        r#"{"message":"ship the next change"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{sent}");
}

#[tokio::test]
async fn a_tool_returns_its_routes_answer() {
    let members = Members::create().await;
    let bob = &members.bob;
    let session = members.live_router(bob, owner_scopes(), harness::bus().await);
    let app = app(&members, bob, owner_scopes()).await;
    let turn = answered_turn(&members).await;
    send_first(&session, &members).await;

    for same in calls(&members, turn.as_str()) {
        let sent = same
            .arguments
            .get("request_body")
            .map_or_else(String::new, Value::to_string);
        let token = Some(bob.token.as_str());
        let (status, route) = exchange(&session, same.method, &same.path, token, &sent).await;
        let (refused, tool) = run(&app, same.tool, &same.arguments).await;

        let case = format!("{} {}", same.tool, same.path);
        assert_eq!(refused, !status.is_success(), "{case}: {tool}");
        assert!(!(same.succeeds && refused), "{case} succeeds: {tool}");
        assert_eq!(comparable(tool), comparable(route), "{case}");
    }

    let actors = members.admitted_actors().await;
    assert_eq!(
        actors,
        vec![bob.actor(); 3],
        "the first message, the route's and the tool's, all Bob's"
    );
    members.cleanup().await;
}
