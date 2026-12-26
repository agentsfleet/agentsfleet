//! Dimension 5.1 (`M265_002` S14): `identity.memberships` is the single access
//! grant, and membership-verified HTTP reads skip re-querying identity tables.

#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions fail the test loudly"
)]

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_auth::principal::{Person, PersonCredential, Principal, Subject};
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{Window, counted_database};
use afd_db::test_util::{FleetSeed, TenantSeed, UserSeed, WorkspaceSeed, mint_id};
use afd_tenant::workspace::Workspaces;
use afd_tenant::workspace::access::{Access, Grant, Role};
use http::{Method, StatusCode};

use crate::harness::{Fleet, send};

/// Browser session bearer recognized by `MockVerifier` in the live harness.
const SESSION: &str = "fixture.header.payload";

fn session_principal(tenant: &Uuid7, subject: &str, scopes: ScopeSet) -> Principal {
    Principal::Person(Person::new(
        PersonCredential::SessionToken {
            workspace_scope: None,
        },
        tenant.clone(),
        Subject::new(subject).expect("fixture subject is not blank"),
        scopes,
    ))
}

fn live_router(db: &Db, subject: &str, scopes: ScopeSet) -> axum::Router {
    Fleet::live(db.clone(), subject, scopes)
        .at(af_core::clock::now())
        .with_live_ownership()
        .with_dashboard_holding(subject, scopes)
        .router()
}

#[tokio::test]
async fn test_integration_identity_grants_only_through_membership() {
    let (lane, owner) = counted_database().await;
    let db = lane.open(DbRole::Api, &[]).await;
    let (tenant, workspace, fleet, user) = (mint_id(), mint_id(), mint_id(), mint_id());
    let subject = format!("user_s14_membership_{user}");
    let email = format!("s14-{user}@example.test");
    seed_without_membership(&db, &tenant, &workspace, &fleet, &user, &subject, &email).await;

    let workspaces = Workspaces::new(db.clone(), Entropy::new());
    let router = live_router(&db, &subject, ScopeSet::from_scopes(&Scope::ALL));
    assert_without_membership(&workspaces, &router, &tenant, &workspace, &fleet, &subject).await;

    grant_membership(&db, &tenant, &user, "member").await;
    assert_with_membership(
        &workspaces,
        &router,
        &owner,
        &tenant,
        &workspace,
        &fleet,
        &user,
        &subject,
    )
    .await;

    drop(workspaces);
    drop(router);
    db.close().await;
    owner.close().await;
    lane.cleanup().await;
}

async fn assert_without_membership(
    workspaces: &Workspaces,
    router: &axum::Router,
    tenant: &Uuid7,
    workspace: &Uuid7,
    fleet: &Uuid7,
    subject: &str,
) {
    let ordinary = session_principal(tenant, subject, ScopeSet::EMPTY);
    assert_eq!(
        workspaces
            .authorize(&ordinary, workspace)
            .await
            .expect("authorize answers"),
        None,
        "home_tenant_id alone must never grant workspace access without a membership row"
    );
    assert_eq!(
        workspaces
            .tenant_of(&ordinary)
            .await
            .expect("tenant_of answers"),
        None,
        "home_tenant_id alone must never grant tenant access without an owner membership row"
    );
    let platform = session_principal(
        tenant,
        subject,
        ScopeSet::from_scopes(&[Scope::WorkspaceAny]),
    );
    assert_eq!(
        workspaces
            .authorize(&platform, workspace)
            .await
            .expect("platform override answers"),
        Some(Access {
            tenant: tenant.clone(),
            user: None,
            grant: Grant::Platform,
        }),
        "platform crossing carries no verified member id"
    );
    let fleet_path = format!("/v1/workspaces/{workspace}/fleets/{fleet}");
    let denied = send(router, Method::GET, &fleet_path, Some(SESSION), "").await;
    assert_eq!(
        denied.status(),
        StatusCode::FORBIDDEN,
        "platform crossing without membership cannot read a workspace fleet"
    );
    let invite_denied = send(
        router,
        Method::POST,
        "/v1/tenants/me/invites",
        Some(SESSION),
        r#"{"email":"reenter@example.test"}"#,
    )
    .await;
    assert_eq!(
        invite_denied.status(),
        StatusCode::FORBIDDEN,
        "evicted user without owner membership cannot issue invites for home_tenant_id"
    );
}

#[expect(
    clippy::too_many_arguments,
    reason = "integration assertion helper over one fixture's identifiers"
)]
async fn assert_with_membership(
    workspaces: &Workspaces,
    router: &axum::Router,
    owner: &Db,
    tenant: &Uuid7,
    workspace: &Uuid7,
    fleet: &Uuid7,
    user: &Uuid7,
    subject: &str,
) {
    let ordinary = session_principal(tenant, subject, ScopeSet::EMPTY);
    assert_eq!(
        workspaces
            .authorize(&ordinary, workspace)
            .await
            .expect("member authorize answers"),
        Some(Access {
            tenant: tenant.clone(),
            user: Some(user.clone()),
            grant: Grant::Membership(Role::Member),
        }),
        "membership grants access and carries the verified user id"
    );
    let fleet_path = format!("/v1/workspaces/{workspace}/fleets/{fleet}");
    assert_single_identity_statement(router, owner, &fleet_path, "fleet read").await;
    let models_path = format!("/v1/workspaces/{workspace}/models");
    assert_single_identity_statement(router, owner, &models_path, "models read").await;
    let invite_denied = send(
        router,
        Method::POST,
        "/v1/tenants/me/invites",
        Some(SESSION),
        r#"{"email":"downgraded@example.test"}"#,
    )
    .await;
    assert_eq!(
        invite_denied.status(),
        StatusCode::FORBIDDEN,
        "downgraded member cannot issue invites for home_tenant_id"
    );
    assert_member_can_delete_fleet(router, &fleet_path).await;
}

async fn assert_member_can_delete_fleet(router: &axum::Router, fleet_path: &str) {
    let read = send(router, Method::GET, fleet_path, Some(SESSION), "").await;
    let body = crate::harness::json_body(read).await;
    let etag = body
        .get("etag")
        .and_then(serde_json::Value::as_str)
        .expect("fleet etag");
    let deleted = crate::harness::send_with_headers(
        router,
        Method::DELETE,
        fleet_path,
        Some(SESSION),
        "",
        &[(http::header::IF_MATCH, etag)],
    )
    .await;
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
}

async fn assert_single_identity_statement(
    router: &axum::Router,
    owner: &Db,
    path: &str,
    label: &str,
) {
    let window = Window::open(owner).await;
    let response = send(router, Method::GET, path, Some(SESSION), "").await;
    let ran = window.close().await;
    assert_eq!(response.status(), StatusCode::OK, "{label} succeeds");
    assert_eq!(
        ran.calls_containing("identity.memberships"),
        1,
        "{label} must run only 1 identity statement: {:?}",
        ran.statements()
    );
    assert_eq!(
        ran.calls_containing("identity.users"),
        1,
        "{label} must not re-read identity.users: {:?}",
        ran.statements()
    );
}

async fn seed_without_membership(
    db: &Db,
    tenant: &Uuid7,
    workspace: &Uuid7,
    fleet: &Uuid7,
    user: &Uuid7,
    subject: &str,
    email: &str,
) {
    let mut connection = db.acquire().await.expect("an API connection");
    TenantSeed::new(tenant)
        .name("s14-tenant")
        .insert(&mut *connection)
        .await
        .expect("tenant seeds");
    WorkspaceSeed::new(workspace, tenant)
        .name("s14-workspace")
        .insert(&mut *connection)
        .await
        .expect("workspace seeds");
    UserSeed::new(user, tenant, subject, email)
        .without_membership()
        .insert(&mut *connection)
        .await
        .expect("user without membership seeds");
    FleetSeed::new(fleet, workspace, tenant, "active")
        .name("s14-fleet")
        .insert(&mut *connection)
        .await
        .expect("fleet seeds");
}

async fn grant_membership(db: &Db, tenant: &Uuid7, user: &Uuid7, role: &str) {
    let mut connection = db.acquire().await.expect("an API connection");
    sqlx::query(
        "INSERT INTO identity.memberships (id, tenant_id, user_id, role, created_at) \
         VALUES ($1, $2, $3, $4, now())",
    )
    .bind(mint_id())
    .bind(tenant)
    .bind(user)
    .bind(role)
    .execute(&mut *connection)
    .await
    .expect("membership seeds");
}
