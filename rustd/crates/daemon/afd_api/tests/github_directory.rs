//! HTTP edge proofs for `/v1/tenants/me/apps/github/repositories*`.
#![cfg(feature = "test-util")]

use std::collections::BTreeMap;

use af_core::error_code;
use afd_api_tenant::services::GithubRepository;
use afd_auth::scope::{Scope, ScopeSet};
use afd_tenant::workspace::access::{Grant, Role};
use http::{Method, StatusCode};
use serde_json::Value;

use crate::harness::{self, Fleet, GithubState, json_body};

const SESSION: &str = "fixture.header.payload";
const SUBJECT: &str = "user_github_directory";
const REPOS_PATH: &str = "/v1/tenants/me/apps/github/repositories";

fn scopes() -> ScopeSet {
    ScopeSet::from_scopes(&[Scope::AppRead])
}

fn router_with(state: GithubState, grant: Grant) -> axum::Router {
    let fleet = Fleet::new()
        .with_dashboard_holding(SUBJECT, scopes())
        .with_github(state);
    fleet.ownership().hold_as(grant);
    fleet.router()
}

#[tokio::test]
async fn github_repositories_route_lists_filters_and_serves_branches_for_members() {
    let repos = vec![
        GithubRepository {
            full_name: "acme/api".to_owned(),
            default_branch: "main".to_owned(),
            private: true,
        },
        GithubRepository {
            full_name: "acme/web".to_owned(),
            default_branch: "develop".to_owned(),
            private: false,
        },
    ];
    let mut branches = BTreeMap::new();
    branches.insert(
        "acme/web".to_owned(),
        vec!["develop".to_owned(), "release/v2".to_owned()],
    );

    let router = router_with(
        GithubState::Connected { repos, branches },
        Grant::Membership(Role::Member),
    );
    let listed = harness::send(&router, Method::GET, REPOS_PATH, Some(SESSION), "").await;
    assert_eq!(listed.status(), StatusCode::OK);
    let doc = json_body(listed).await;
    assert_eq!(doc.get("connected").and_then(Value::as_bool), Some(true));
    assert_eq!(
        doc.get("items").and_then(Value::as_array).map(Vec::len),
        Some(2)
    );

    let filtered = harness::send(
        &router,
        Method::GET,
        "/v1/tenants/me/apps/github/repositories?q=%20web%20&cursor=%200%20",
        Some(SESSION),
        "",
    )
    .await;
    assert_eq!(filtered.status(), StatusCode::OK);
    let filtered_doc = json_body(filtered).await;
    assert_eq!(
        filtered_doc
            .get("items")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );
    assert_eq!(
        filtered_doc
            .pointer("/items/0/full_name")
            .and_then(Value::as_str),
        Some("acme/web")
    );

    let br = harness::send(
        &router,
        Method::GET,
        "/v1/tenants/me/apps/github/repositories/acme/web/branches?cursor=1",
        Some(SESSION),
        "",
    )
    .await;
    assert_eq!(br.status(), StatusCode::OK);
    let br_doc = json_body(br).await;
    assert_eq!(
        br_doc.get("default_branch").and_then(Value::as_str),
        Some("develop")
    );
    assert_eq!(
        br_doc.get("items").and_then(Value::as_array).map(Vec::len),
        Some(2)
    );

    let unauth = harness::send(
        &router,
        Method::GET,
        "/v1/tenants/me/apps/github/repositories/other/secret/branches",
        Some(SESSION),
        "",
    )
    .await;
    assert_eq!(unauth.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        json_body(unauth)
            .await
            .get("error_code")
            .and_then(Value::as_str),
        Some(error_code::AUTH_FORBIDDEN.as_str())
    );

    let long = "a".repeat(101);
    for bad in [
        "/v1/tenants/me/apps/github/repositories/./web/branches".to_owned(),
        "/v1/tenants/me/apps/github/repositories/acme/bad!name/branches".to_owned(),
        format!("/v1/tenants/me/apps/github/repositories/{long}/web/branches"),
    ] {
        let resp = harness::send(&router, Method::GET, &bad, Some(SESSION), "").await;
        assert_eq!(resp.status(), StatusCode::BAD_REQUEST, "{bad}");
    }
}

#[tokio::test]
async fn github_repositories_route_maps_disconnected_and_reconnect_states() {
    let disconnected = router_with(GithubState::Disconnected, Grant::Membership(Role::Owner));
    let disc_repos = harness::send(&disconnected, Method::GET, REPOS_PATH, Some(SESSION), "").await;
    assert_eq!(disc_repos.status(), StatusCode::OK);
    let disc_doc = json_body(disc_repos).await;
    assert_eq!(
        disc_doc.get("connected").and_then(Value::as_bool),
        Some(false)
    );
    assert_eq!(
        disc_doc
            .get("items")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(0)
    );

    let disc_br = harness::send(
        &disconnected,
        Method::GET,
        "/v1/tenants/me/apps/github/repositories/acme/web/branches",
        Some(SESSION),
        "",
    )
    .await;
    assert_eq!(disc_br.status(), StatusCode::CONFLICT);
    let disc_body = json_body(disc_br).await;
    assert_eq!(
        disc_body.get("error_code").and_then(Value::as_str),
        Some(error_code::FLEET_PROVIDER_NOT_CONNECTED.as_str())
    );
    assert_eq!(
        disc_body.get("current_state").and_then(Value::as_str),
        Some("not_connected")
    );

    let reconnect = router_with(
        GithubState::ReconnectRequired,
        Grant::Membership(Role::Owner),
    );
    let rc_resp = harness::send(&reconnect, Method::GET, REPOS_PATH, Some(SESSION), "").await;
    assert_eq!(rc_resp.status(), StatusCode::CONFLICT);
    let rc_body = json_body(rc_resp).await;
    assert_eq!(
        rc_body.get("error_code").and_then(Value::as_str),
        Some(error_code::GH_RECONNECT_REQUIRED.as_str())
    );
    assert_eq!(
        rc_body.get("current_state").and_then(Value::as_str),
        Some("reconnect_required")
    );
}

#[tokio::test]
async fn github_repositories_route_maps_unavailable_and_rejects_oversized_queries() {
    let unavailable = router_with(
        GithubState::Unavailable("upstream 500".to_owned()),
        Grant::Membership(Role::Owner),
    );
    let unavail_resp =
        harness::send(&unavailable, Method::GET, REPOS_PATH, Some(SESSION), "").await;
    assert_eq!(unavail_resp.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(
        json_body(unavail_resp)
            .await
            .get("error_code")
            .and_then(Value::as_str),
        Some(error_code::APP_VENDOR_DEADLINE.as_str())
    );

    let bad_q = format!("{REPOS_PATH}?q={}", "a".repeat(260));
    let bad_q_resp = harness::send(&unavailable, Method::GET, &bad_q, Some(SESSION), "").await;
    assert_eq!(bad_q_resp.status(), StatusCode::BAD_REQUEST);
    let bad_q_body = json_body(bad_q_resp).await;
    assert_eq!(
        bad_q_body.get("error_code").and_then(Value::as_str),
        Some(error_code::INVALID_REQUEST.as_str())
    );
    assert_eq!(
        bad_q_body.get("detail").and_then(Value::as_str),
        Some("Query parameters must be valid non-empty bounded strings.")
    );

    let bad_cursor = format!(
        "{REPOS_PATH}/acme/widget/branches?cursor={}",
        "c".repeat(250)
    );
    let bad_cursor_resp =
        harness::send(&unavailable, Method::GET, &bad_cursor, Some(SESSION), "").await;
    assert_eq!(bad_cursor_resp.status(), StatusCode::BAD_REQUEST);
    let bad_cursor_body = json_body(bad_cursor_resp).await;
    assert_eq!(
        bad_cursor_body.get("error_code").and_then(Value::as_str),
        Some(error_code::INVALID_REQUEST.as_str())
    );
    assert_eq!(
        bad_cursor_body.get("detail").and_then(Value::as_str),
        Some("Cursor must be a bounded string without control characters.")
    );
}
