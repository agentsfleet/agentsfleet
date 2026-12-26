//! The fleet access, access-restriction, and checkout-repository HTTP edge.
//!
//! Row behaviour against live Postgres is proved in `afd_approval` and
//! `test_integration_fleet_routes/access.rs`. This suite drives the production
//! stores over an unreachable Postgres so every request that gets past the edge
//! ends at `503 Service Unavailable`, proving scope rungs, ownership, path
//! parsing, and outage transport class.
#![cfg(feature = "test-util")]

use crate::harness;
use crate::harness::field_of;

use std::collections::BTreeMap;

use af_core::error_code;
use afd_api_tenant::services::GithubRepository;
use afd_auth::scope::{Scope, ScopeSet};
use http::{Method, StatusCode};
use serde_json::Value;

use self::harness::{Fleet, GithubState, OWNED_WORKSPACE};

const SESSION: &str = "fixture.header.payload";
const SUBJECT: &str = "user_2access";
const FLEET: &str = "01924f4e-0000-7000-8000-00000000f1ee";
const RESTRICTION: &str = "01924f4e-0000-7000-8000-0000000067a7";
const REPOSITORY: &str = "01924f4e-0000-7000-8000-000000007e90";

const ACCESS_READ: ScopeSet = ScopeSet::from_scopes(&[Scope::AccessRead]);
const ACCESS_WRITE: ScopeSet = ScopeSet::from_scopes(&[Scope::AccessWrite]);
const APPROVAL_RESOLVE: ScopeSet = ScopeSet::from_scopes(&[Scope::ApprovalResolve]);
const FLEET_READ: ScopeSet = ScopeSet::from_scopes(&[Scope::FleetRead]);
const FLEET_WRITE: ScopeSet = ScopeSet::from_scopes(&[Scope::FleetWrite]);
const ALL_ACCESS: ScopeSet = ScopeSet::from_scopes(&[
    Scope::AccessRead,
    Scope::AccessWrite,
    Scope::ApprovalResolve,
    Scope::FleetRead,
    Scope::FleetWrite,
]);

fn access_path() -> String {
    format!("/v1/workspaces/{OWNED_WORKSPACE}/fleets/{FLEET}/access")
}

fn restrictions_path() -> String {
    format!("/v1/workspaces/{OWNED_WORKSPACE}/fleets/{FLEET}/access-restrictions")
}

fn restriction_item() -> String {
    format!("{}/{RESTRICTION}", restrictions_path())
}

fn repositories_path() -> String {
    format!("/v1/workspaces/{OWNED_WORKSPACE}/fleets/{FLEET}/repositories")
}

fn repository_item() -> String {
    format!("{}/{REPOSITORY}", repositories_path())
}

async fn send(
    scopes: ScopeSet,
    method: Method,
    path: &str,
    body: &str,
) -> axum::response::Response {
    let router = Fleet::new()
        .with_dashboard_holding(SUBJECT, scopes)
        .with_github(GithubState::Connected {
            repos: vec![GithubRepository {
                full_name: "acme/widget".to_owned(),
                default_branch: "main".to_owned(),
                private: true,
            }],
            branches: BTreeMap::new(),
        })
        .router();
    harness::send(&router, method, path, Some(SESSION), body).await
}

async fn authorised(method: Method, path: &str, body: &str) -> axum::response::Response {
    send(ALL_ACCESS, method, path, body).await
}

/// Reading access does not confer restricting or restoring; restricting
/// (`access:write`) does not confer restoring (`approval:resolve`).
#[tokio::test]
async fn scope_rungs_separate_read_restrict_and_restore() {
    let read = send(ACCESS_READ, Method::GET, &access_path(), "").await;
    assert_ne!(read.status(), StatusCode::FORBIDDEN);

    let restrict_as_reader = send(
        ACCESS_READ,
        Method::POST,
        &restrictions_path(),
        r#"{"namespace":"vault","name":"github"}"#,
    )
    .await;
    assert_eq!(restrict_as_reader.status(), StatusCode::FORBIDDEN);

    let restore_as_writer = send(ACCESS_WRITE, Method::DELETE, &restriction_item(), "").await;
    assert_eq!(
        restore_as_writer.status(),
        StatusCode::FORBIDDEN,
        "lifting a restriction has the same effect as Approve and requires approval:resolve"
    );

    let restore_with_approval =
        send(APPROVAL_RESOLVE, Method::DELETE, &restriction_item(), "").await;
    assert_ne!(restore_with_approval.status(), StatusCode::FORBIDDEN);
}

/// `access:write` implies `access:read` through the hierarchy closure.
#[tokio::test]
async fn access_write_carries_access_read() {
    let listed = send(ACCESS_WRITE, Method::GET, &access_path(), "").await;
    assert_ne!(listed.status(), StatusCode::FORBIDDEN);
}

/// Checkout repositories follow `fleet:read` / `fleet:write`.
#[tokio::test]
async fn repository_scope_rungs_follow_fleet_scopes() {
    let read = send(FLEET_READ, Method::GET, &repositories_path(), "").await;
    assert_ne!(read.status(), StatusCode::FORBIDDEN);

    let add_as_reader = send(
        FLEET_READ,
        Method::POST,
        &repositories_path(),
        r#"{"provider":"github","repository":"acme/widget"}"#,
    )
    .await;
    assert_eq!(add_as_reader.status(), StatusCode::FORBIDDEN);

    let add_as_writer = send(
        FLEET_WRITE,
        Method::POST,
        &repositories_path(),
        r#"{"provider":"github","repository":"acme/widget"}"#,
    )
    .await;
    assert_ne!(add_as_writer.status(), StatusCode::FORBIDDEN);

    let patch_as_reader = send(
        FLEET_READ,
        Method::PATCH,
        &repository_item(),
        r#"{"base_branch":"release"}"#,
    )
    .await;
    assert_eq!(patch_as_reader.status(), StatusCode::FORBIDDEN);

    let patch_as_writer = send(
        FLEET_WRITE,
        Method::PATCH,
        &repository_item(),
        r#"{"base_branch":"release"}"#,
    )
    .await;
    assert_ne!(patch_as_writer.status(), StatusCode::FORBIDDEN);
}

/// Malformed fleet ids are refused at the door with 400 on every route.
#[tokio::test]
async fn a_fleet_id_that_is_not_an_identifier_is_refused_at_the_door() {
    let root = format!("/v1/workspaces/{OWNED_WORKSPACE}/fleets/not-a-uuid");
    for (method, path, body) in [
        (Method::GET, format!("{root}/access"), ""),
        (
            Method::POST,
            format!("{root}/access-restrictions"),
            r#"{"namespace":"vault","name":"github"}"#,
        ),
        (
            Method::DELETE,
            format!("{root}/access-restrictions/{RESTRICTION}"),
            "",
        ),
        (Method::GET, format!("{root}/repositories"), ""),
        (
            Method::POST,
            format!("{root}/repositories"),
            r#"{"provider":"github","repository":"acme/widget"}"#,
        ),
        (
            Method::PATCH,
            format!("{root}/repositories/{REPOSITORY}"),
            r#"{"base_branch":"release"}"#,
        ),
        (
            Method::DELETE,
            format!("{root}/repositories/{REPOSITORY}"),
            "",
        ),
    ] {
        let response = authorised(method.clone(), &path, body).await;
        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "{method} {path}"
        );
        assert_eq!(
            field_of(response, "error_code").await,
            error_code::INVALID_REQUEST.as_str(),
            "{method} {path}"
        );
    }
}

/// Malformed restriction or repository ids are refused at the door with 400.
#[tokio::test]
async fn malformed_item_ids_are_refused_as_invalid_request() {
    let bad_restriction = authorised(
        Method::DELETE,
        &format!("{}/not-a-uuid", restrictions_path()),
        "",
    )
    .await;
    assert_eq!(bad_restriction.status(), StatusCode::BAD_REQUEST);
    let doc = harness::json_body(bad_restriction).await;
    assert_eq!(
        doc.get("error_code").and_then(Value::as_str),
        Some(error_code::INVALID_REQUEST.as_str())
    );

    let bad_repo = authorised(
        Method::DELETE,
        &format!("{}/not-a-uuid", repositories_path()),
        "",
    )
    .await;
    assert_eq!(bad_repo.status(), StatusCode::BAD_REQUEST);
    let doc = harness::json_body(bad_repo).await;
    assert_eq!(
        doc.get("error_code").and_then(Value::as_str),
        Some(error_code::INVALID_REQUEST.as_str())
    );

    let bad_patch_id = authorised(
        Method::PATCH,
        &format!("{}/not-a-uuid", repositories_path()),
        r#"{"base_branch":"main"}"#,
    )
    .await;
    assert_eq!(bad_patch_id.status(), StatusCode::BAD_REQUEST);

    let bad_patch_body = authorised(Method::PATCH, &repository_item(), "{invalid").await;
    assert_eq!(bad_patch_body.status(), StatusCode::BAD_REQUEST);

    let bad_patch_branch = authorised(
        Method::PATCH,
        &repository_item(),
        r#"{"base_branch":"bad..branch"}"#,
    )
    .await;
    assert_eq!(bad_patch_branch.status(), StatusCode::BAD_REQUEST);
}

/// An unreachable datastore reports 503 on every route.
#[tokio::test]
async fn an_unreachable_datastore_answers_the_outage_class() {
    for (method, path, body) in [
        (Method::GET, access_path(), ""),
        (
            Method::POST,
            restrictions_path(),
            r#"{"namespace":"vault","name":"github"}"#,
        ),
        (Method::DELETE, restriction_item(), ""),
        (Method::GET, repositories_path(), ""),
        (
            Method::POST,
            repositories_path(),
            r#"{"provider":"github","repository":"acme/widget"}"#,
        ),
        (
            Method::PATCH,
            repository_item(),
            r#"{"base_branch":"release"}"#,
        ),
        (Method::DELETE, repository_item(), ""),
    ] {
        let response = authorised(method.clone(), &path, body).await;
        assert_eq!(
            response.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "{method} {path}"
        );
        assert_eq!(
            field_of(response, "error_code").await,
            error_code::INTERNAL_DB_UNAVAILABLE.as_str(),
            "{method} {path}"
        );
    }
}
