//! A member's API key over the production router and live Postgres: it reaches
//! John's workspace as Bob's browser session does, is withheld owner-only routes,
//! and stops the moment John removes Bob.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use af_core::error_code;
use afd_tenant::workspace::access::ROLE_MEMBER;
use axum::Router;
use http::{Method, StatusCode};
use serde_json::Value;

use crate::harness::{self, exchange, items};
use crate::integration_workspace_members::fixture::{Members, Person, owner_scopes};

const LIST: &str = "/v1/tenants/me/workspaces";

async fn mint_api_key(router: &Router, who: &Person) -> String {
    let (status, key) = exchange(
        router,
        Method::POST,
        "/v1/api-keys",
        Some(&who.token),
        r#"{"key_name":"members-cli"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{key}");
    key.get("key")
        .and_then(Value::as_str)
        .expect("the minted secret is in the response")
        .to_owned()
}

fn workspace_path(owner: &Person, rest: &str) -> String {
    format!("/v1/workspaces/{}{rest}", owner.workspace.as_str())
}

#[tokio::test]
async fn a_member_api_key_reads_and_is_withheld_owner_routes() {
    let members = Members::create().await;
    let router = members.router(&members.bob, owner_scopes());
    let api_key = mint_api_key(&router, &members.bob).await;
    assert_reads_as_a_member(&router, &members.john, "ak_", &api_key).await;
    assert_withheld_owner_routes(&router, &members.john, "ak_", &api_key).await;
    members.cleanup().await;
}

async fn assert_reads_as_a_member(router: &Router, owner: &Person, class: &str, token: &str) {
    for rest in ["/fleets", "/secrets"] {
        let (status, body) = exchange(
            router,
            Method::GET,
            &workspace_path(owner, rest),
            Some(token),
            "",
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{class} reads {rest}: {body}");
    }
    let (status, list) = exchange(router, Method::GET, LIST, Some(token), "").await;
    assert_eq!(status, StatusCode::OK, "{class}: {list}");
    let owners = items(&list)
        .iter()
        .find(|item| item.get("id").and_then(Value::as_str) == Some(owner.workspace.as_str()))
        .expect("the owner's workspace is listed for every credential");
    assert_eq!(
        owners.get("role").and_then(Value::as_str),
        Some(ROLE_MEMBER),
        "{class}"
    );
}

async fn assert_withheld_owner_routes(router: &Router, owner: &Person, class: &str, token: &str) {
    let connect = format!(
        "/v1/tenants/me/connectors/github/connect?workspace_id={}",
        owner.workspace
    );
    for (method, path, body) in [
        (
            Method::PUT,
            workspace_path(owner, "/secrets/FIXTURE"),
            r#"{"value":"x"}"#,
        ),
        (Method::POST, connect, "{}"),
    ] {
        let (status, refused) = exchange(router, method, &path, Some(token), body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{class} {path}: {refused}");
        assert_eq!(
            harness::error_code(&refused),
            Some(error_code::AUTH_OWNER_ONLY.as_str()),
            "{class} {path}"
        );
    }
}

#[tokio::test]
async fn a_removed_member_is_refused_on_the_next_request_by_api_key() {
    let members = Members::create().await;
    let router = members.router(&members.bob, owner_scopes());
    let api_key = mint_api_key(&router, &members.bob).await;
    let fleets = workspace_path(&members.john, "/fleets");
    let (status, _) = exchange(&router, Method::GET, &fleets, Some(&api_key), "").await;
    assert_eq!(status, StatusCode::OK);

    let john = members.live(&members.john, owner_scopes()).await;
    let (status, removed) = exchange(
        &john,
        Method::DELETE,
        &format!("/v1/tenants/me/members/{}", members.bob.user),
        Some(&members.john.token),
        "",
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{removed}");

    let (status, refused) = exchange(&router, Method::GET, &fleets, Some(&api_key), "").await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(
        harness::error_code(&refused),
        Some(error_code::AUTH_FORBIDDEN.as_str()),
    );
    members.cleanup().await;
}
