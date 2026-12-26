//! System workspace fences, stated secret kinds, closed platform-key names,
//! host-unique sign-ins, atomic `replaces`, and fail-closed `Unplaceable` rows.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

mod host_sign_in;
mod security_fences;

use af_core::error_code;
use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::Db;
use afd_db::config::DbRole;
use afd_db::test_util::{TenantSeed, TestDatabase, UserSeed, WorkspaceSeed, mint_id};
use axum::Router;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::harness::{Fleet, json_body, send};

pub(super) struct Fixture {
    lane: TestDatabase,
    pub(super) database: Db,
    pub(super) tenant: Uuid7,
    pub(super) tenant_ws: Uuid7,
    pub(super) system_ws: Uuid7,
    user: Uuid7,
    subject: String,
    pub(super) token: String,
}

impl Fixture {
    pub(super) async fn create() -> Self {
        let lane = TestDatabase::shared();
        let bits = format!("{}{}", mint_id(), mint_id()).replace('-', "");
        let fixture = Self {
            database: lane.open(DbRole::Api, &[]).await,
            tenant: mint_id(),
            tenant_ws: mint_id(),
            system_ws: mint_id(),
            user: mint_id(),
            subject: format!("user_sys_ws_{}", mint_id()),
            token: format!("ak_{bits}"),
            lane,
        };
        let mut conn = fixture.database.acquire().await.expect("api conn");
        TenantSeed::new(&fixture.tenant)
            .name("System workspace test")
            .insert(&mut *conn)
            .await
            .expect("tenant");
        WorkspaceSeed::new(&fixture.tenant_ws, &fixture.tenant)
            .name("ordinary")
            .insert(&mut *conn)
            .await
            .expect("tenant ws");
        WorkspaceSeed::new(&fixture.system_ws, &fixture.tenant)
            .name("system")
            .insert(&mut *conn)
            .await
            .expect("system ws");
        UserSeed::new(
            &fixture.user,
            &fixture.tenant,
            &fixture.subject,
            "sys-ws@example.test",
        )
        .insert(&mut *conn)
        .await
        .expect("user");
        fixture
    }

    pub(super) fn router(&self, scopes: ScopeSet, with_system: bool) -> Router {
        let mut fleet = Fleet::live(self.database.clone(), &self.subject, scopes)
            .with_live_api_key(&self.token, &self.subject)
            .with_live_ownership();
        if with_system {
            fleet = fleet.with_platform_admin(self.system_ws.clone());
        }
        fleet.router()
    }

    pub(super) async fn cleanup(self) {
        let mut conn = self.database.acquire().await.expect("api conn");
        sqlx::query("DELETE FROM identity.tenants WHERE id = $1")
            .bind(&self.tenant)
            .execute(&mut *conn)
            .await
            .expect("cleanup tenant");
        drop(conn);
        drop(self.database);
        self.lane.cleanup().await;
    }
}

pub(super) fn code(doc: &Value) -> Option<&str> {
    doc.get("error_code").and_then(Value::as_str)
}

#[tokio::test]
async fn test_integration_system_workspace_refuses_fleets_and_unscoped_writes() {
    let f = Fixture::create().await;
    let owner_scopes = ScopeSet::from_scopes(&[
        Scope::FleetRead,
        Scope::FleetAdmin,
        Scope::SecretRead,
        Scope::SecretWrite,
        Scope::AppWrite,
    ]);
    let owner = f.router(owner_scopes, true);
    let admin = f.router(ScopeSet::from_scopes(&Scope::ALL), true);

    let capture = Capture::install();
    let fleet_refused = send(
        &admin,
        Method::POST,
        &format!("/v1/workspaces/{}/fleets", f.system_ws),
        Some(&f.token),
        r#"{"name":"forbidden-fleet"}"#,
    )
    .await;
    assert_eq!(fleet_refused.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        code(&json_body(fleet_refused).await),
        Some(error_code::FLEET_SYSTEM_WORKSPACE.as_str())
    );
    assert!(capture.events().iter().any(|ev| {
        ev.field("event") == Some("system_workspace_write_refused")
            && ev.field("reason") == Some("fleet_create")
    }));
    drop(capture);

    let sys_secrets = format!("/v1/workspaces/{}/secrets", f.system_ws);
    let capture = Capture::install();
    let denied = send(
        &owner,
        Method::POST,
        &sys_secrets,
        Some(&f.token),
        r#"{"name":"search-exa","kind":"platform_key","data":{"api_key":"k"}}"#,
    )
    .await;
    assert_eq!(denied.status(), StatusCode::FORBIDDEN);
    assert_eq!(
        code(&json_body(denied).await),
        Some(error_code::AUTH_INSUFFICIENT_SCOPE.as_str())
    );
    assert!(capture.events().iter().any(|ev| {
        ev.field("event") == Some("system_workspace_write_refused")
            && ev.field("reason") == Some("missing_scope")
    }));
    drop(capture);
    f.cleanup().await;
}

#[tokio::test]
async fn test_integration_system_workspace_enforces_kinds_and_closed_platform_names() {
    let f = Fixture::create().await;
    let admin_scopes = ScopeSet::from_scopes(&Scope::ALL);
    let admin = f.router(admin_scopes, true);
    let no_system = f.router(admin_scopes, false);
    let sys_secrets = format!("/v1/workspaces/{}/secrets", f.system_ws);
    let tenant_secrets = format!("/v1/workspaces/{}/secrets", f.tenant_ws);

    for (router, label) in [(&admin, "tenant workspace"), (&no_system, "knob unset")] {
        let bad = send(
            router,
            Method::POST,
            &tenant_secrets,
            Some(&f.token),
            r#"{"name":"search-exa","kind":"platform_key","data":{"api_key":"k"}}"#,
        )
        .await;
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST, "{label}");
    }
    for (name, kind, data) in [
        ("my-tok", "custom_secret", json!({"token": "t"})),
        ("my-hook", "webhook_secret", json!({"webhook_secret": "s"})),
    ] {
        let body = json!({"name": name, "kind": kind, "data": data}).to_string();
        let bad = send(&admin, Method::POST, &sys_secrets, Some(&f.token), &body).await;
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST, "{kind}");
    }
    for bad_name in [
        "posthog-analytics",
        "search-exaa",
        "model-anthropic",
        "exa",
        "app-unlisted-mcp",
    ] {
        let body = json!({"name": bad_name, "kind": "platform_key", "data": {"api_key": "k"}});
        let bad = send(
            &admin,
            Method::POST,
            &sys_secrets,
            Some(&f.token),
            &body.to_string(),
        )
        .await;
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST, "{bad_name}");
    }
    for good_name in ["analytics-posthog", "search-exa", "storage-r2"] {
        let body = json!({"name": good_name, "kind": "platform_key", "data": {"api_key": "k"}});
        let ok = send(
            &admin,
            Method::POST,
            &sys_secrets,
            Some(&f.token),
            &body.to_string(),
        )
        .await;
        assert_eq!(ok.status(), StatusCode::CREATED, "{good_name}");
    }
    f.cleanup().await;
}

#[tokio::test]
async fn test_integration_system_workspace_model_names_and_put_kind_retention() {
    let f = Fixture::create().await;
    let admin = f.router(ScopeSet::from_scopes(&Scope::ALL), true);
    let sys_secrets = format!("/v1/workspaces/{}/secrets", f.system_ws);
    let tenant_secrets = format!("/v1/workspaces/{}/secrets", f.tenant_ws);

    for bad_name in ["anthropic", "model-openai"] {
        let body = json!({
            "name": bad_name,
            "kind": "provider_key",
            "data": {"provider": "anthropic", "api_key": "sk"}
        });
        let bad = send(
            &admin,
            Method::POST,
            &sys_secrets,
            Some(&f.token),
            &body.to_string(),
        )
        .await;
        assert_eq!(bad.status(), StatusCode::BAD_REQUEST, "{bad_name}");
    }
    let ok_model = send(
        &admin,
        Method::POST,
        &sys_secrets,
        Some(&f.token),
        r#"{"name":"model-anthropic","kind":"provider_key","data":{"provider":"anthropic","api_key":"sk-1"}}"#,
    )
    .await;
    assert_eq!(ok_model.status(), StatusCode::CREATED);

    let bad_custom = send(
        &admin,
        Method::POST,
        &tenant_secrets,
        Some(&f.token),
        r#"{"name":"bad-custom","kind":"custom_secret","data":{"provider":"openai","token":"t"}}"#,
    )
    .await;
    assert_eq!(bad_custom.status(), StatusCode::BAD_REQUEST);

    let keep_kind = send(
        &admin,
        Method::PUT,
        &format!("{sys_secrets}/model-anthropic"),
        Some(&f.token),
        r#"{"data":{"provider":"anthropic","api_key":"sk-2"}}"#,
    )
    .await;
    assert_eq!(keep_kind.status(), StatusCode::OK);
    let wrong_body = send(
        &admin,
        Method::PUT,
        &format!("{sys_secrets}/model-anthropic"),
        Some(&f.token),
        r#"{"data":{"token":"not-a-provider-key"}}"#,
    )
    .await;
    assert_eq!(wrong_body.status(), StatusCode::BAD_REQUEST);
    f.cleanup().await;
}
