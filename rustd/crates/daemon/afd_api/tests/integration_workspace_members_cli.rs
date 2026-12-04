//! A member's terminal credential and API key, over the production router and
//! live Postgres: they reach John's workspace as Bob's browser session does,
//! are withheld the owner-only routes the same way, and stop the moment John
//! removes Bob.
//!
//! Both credentials are minted through their own routes by Bob's browser
//! session and then authenticated against the stored rows, so the access
//! decision is the production resolver reading real membership rows for a
//! credential that never carried a session claim.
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

/// Bob's two non-browser credentials, each named for the assertion that
/// fails on it.
struct Minted {
    terminal: String,
    api_key: String,
}

impl Minted {
    fn each(&self) -> [(&'static str, &str); 2] {
        [("afc_", &self.terminal), ("agt_t", &self.api_key)]
    }
}

/// Mints a terminal credential and an API key with `who`'s browser session.
async fn mint(router: &Router, who: &Person) -> Minted {
    let (status, terminal) = exchange(
        router,
        Method::POST,
        "/v1/cli-credentials",
        Some(&who.token),
        r#"{"machine_name":"members-cli"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{terminal}");
    let (status, key) = exchange(
        router,
        Method::POST,
        "/v1/api-keys",
        Some(&who.token),
        r#"{"key_name":"members-cli"}"#,
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{key}");
    Minted {
        terminal: field(&terminal, "credential"),
        api_key: field(&key, "key"),
    }
}

fn field(document: &Value, name: &str) -> String {
    document
        .get(name)
        .and_then(Value::as_str)
        .expect("the minted secret is in the response")
        .to_owned()
}

fn workspace_path(owner: &Person, rest: &str) -> String {
    format!("/v1/workspaces/{}{rest}", owner.workspace.as_str())
}

#[tokio::test]
async fn a_member_cli_credential_and_api_key_read_and_are_withheld_owner_routes() {
    let members = Members::create().await;
    let router = members.router(&members.bob, owner_scopes());
    let minted = mint(&router, &members.bob).await;
    for (class, token) in minted.each() {
        assert_reads_as_a_member(&router, &members.john, class, token).await;
        assert_withheld_owner_routes(&router, &members.john, class, token).await;
    }
    members.cleanup().await;
}

/// `token` reads `owner`'s fleets and secret names, and lists their workspace
/// with the `member` role.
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

/// `token` is refused writing a secret and connecting an app in `owner`'s
/// workspace, with the owner-only code.
async fn assert_withheld_owner_routes(router: &Router, owner: &Person, class: &str, token: &str) {
    for (method, rest, body) in [
        (Method::PUT, "/secrets/FIXTURE", r#"{"value":"x"}"#),
        (Method::POST, "/connectors/github/connect", "{}"),
    ] {
        let (status, refused) = exchange(
            router,
            method,
            &workspace_path(owner, rest),
            Some(token),
            body,
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{class} {rest}: {refused}");
        assert_eq!(
            harness::error_code(&refused),
            Some(error_code::AUTH_OWNER_ONLY.as_str()),
            "{class} {rest}"
        );
    }
}

#[tokio::test]
async fn a_removed_member_is_refused_on_the_next_request_by_every_credential() {
    let members = Members::create().await;
    let router = members.router(&members.bob, owner_scopes());
    let minted = mint(&router, &members.bob).await;
    let fleets = workspace_path(&members.john, "/fleets");
    for (class, token) in minted.each() {
        let (status, _) = exchange(&router, Method::GET, &fleets, Some(token), "").await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{class} reaches John's before removal"
        );
    }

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

    for (class, token) in minted.each() {
        let (status, refused) = exchange(&router, Method::GET, &fleets, Some(token), "").await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{class}: {refused}");
        assert_eq!(
            harness::error_code(&refused),
            Some(error_code::AUTH_FORBIDDEN.as_str()),
            "{class}"
        );
    }
    members.cleanup().await;
}
