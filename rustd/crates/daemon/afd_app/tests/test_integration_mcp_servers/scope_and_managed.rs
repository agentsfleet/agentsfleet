//! Scope authority, invalid-patch combinations, and managed hosted server refusal tests.

use af_core::error_code;
use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use afd_app::mcp::{AuthKind, McpEndpointUrl, McpServerPatch};
use afd_app::registry::test_apps::{app_entry, publish_app};
use afd_db::test_util::{TestDatabase, mint_id};

use super::fixture::{Fixture, NOW, sample_server};

#[tokio::test]
async fn test_integration_mcp_scope_and_invalid_patch_edges() {
    let fx = Fixture::setup().await;
    let created = fx
        .servers
        .create(
            &fx.tenant,
            sample_server("scoped-mcp", Some("tok_scoped")),
            NOW,
        )
        .await
        .expect("create bearer server");

    assert_scope_and_absent_delete(&fx, &created.id).await;
    assert_invalid_auth_patches(&fx, &created.id).await;
    assert_managed_server_refusals(&fx).await;
    fx.cleanup().await;
}

async fn assert_scope_and_absent_delete(fx: &Fixture, id: &Uuid7) {
    let err = fx
        .servers
        .update_authorized(
            &fx.tenant,
            id,
            McpServerPatch {
                display_name: Some("Denied".to_owned()),
                ..McpServerPatch::default()
            },
            false,
            NOW,
        )
        .await
        .expect_err("update without secret:write must fail");
    assert_eq!(err.code(), error_code::AUTH_INSUFFICIENT_SCOPE);

    let del_denied = fx
        .servers
        .delete_authorized(&fx.tenant, id, false)
        .await
        .expect_err("delete without secret:write must fail");
    assert_eq!(del_denied.code(), error_code::AUTH_INSUFFICIENT_SCOPE);
    assert!(
        !fx.servers
            .delete_authorized(&fx.tenant, &mint_id(), true)
            .await
            .expect("absent delete returns false")
    );
}

async fn assert_invalid_auth_patches(fx: &Fixture, id: &Uuid7) {
    for bad_patch in [
        McpServerPatch {
            auth_kind: Some(AuthKind::None),
            token: Some(SecretString::new("tok".to_owned())),
            ..McpServerPatch::default()
        },
        McpServerPatch {
            auth_kind: Some(AuthKind::BearerSecret),
            auth_header: Some(Some("X-API-Key".to_owned())),
            ..McpServerPatch::default()
        },
        McpServerPatch {
            auth_kind: Some(AuthKind::HeaderSecret),
            auth_header: Some(None),
            token: Some(SecretString::new("tok".to_owned())),
            ..McpServerPatch::default()
        },
    ] {
        let err = fx
            .servers
            .update(&fx.tenant, id, bad_patch, NOW)
            .await
            .expect_err("invalid auth combination must fail");
        assert_eq!(err.code(), error_code::INVALID_REQUEST);
    }
}

async fn assert_managed_server_refusals(fx: &Fixture) {
    let app = publish_app(&TestDatabase::shared(), app_entry("amber-otter-mcp")).await;
    let managed_id = mint_id();
    let mut conn = fx.database.acquire().await.expect("conn");
    sqlx::query(
        "INSERT INTO app.mcp_servers \
           (id, tenant_id, name, display_name, endpoint_url, auth_kind, secret_name, \
            enabled, probe_status, resource_version, created_at, updated_at) \
         VALUES ($1, $2, $3, 'Hosted Otter', $4, 'bearer_secret', $3, true, '{}'::jsonb, 1, now(), now())",
    )
    .bind(&managed_id)
    .bind(&fx.tenant)
    .bind(app.id())
    .bind(app.mcp_resource().expect("resource"))
    .execute(&mut *conn)
    .await
    .expect("seed managed server");
    drop(conn);

    let managed_patch = fx
        .servers
        .update(
            &fx.tenant,
            &managed_id,
            McpServerPatch {
                endpoint_url: Some(
                    McpEndpointUrl::parse("https://other.example/mcp").expect("url"),
                ),
                ..McpServerPatch::default()
            },
            NOW,
        )
        .await
        .expect_err("managed endpoint edit must fail");
    assert_eq!(managed_patch.code(), error_code::INVALID_REQUEST);
    let managed_del = fx
        .servers
        .delete(&fx.tenant, &managed_id)
        .await
        .expect_err("managed delete must fail");
    assert_eq!(managed_del.code(), error_code::INVALID_REQUEST);
}

#[tokio::test]
async fn deleting_a_custom_server_removes_only_its_own_tenant_token() {
    let (owner, other) = (Fixture::setup().await, Fixture::setup().await);
    let server = owner
        .servers
        .create(
            &owner.tenant,
            sample_server("docs", Some("fixture-token")),
            NOW,
        )
        .await
        .expect("create token-backed server");
    let key = server.secret_name.as_deref().expect("inline token key");
    let kind = afd_vault::Kind::McpToken;
    other
        .seed_tenant_secret(key, kind, r#"{"token":"other-fixture"}"#)
        .await;

    let exists = |tenant| owner.vault.tenant_exists_with_kind(tenant, key, kind);
    assert!(
        !other
            .servers
            .delete(&other.tenant, &server.id)
            .await
            .expect("foreign id")
    );
    assert!(
        exists(&owner.tenant)
            .await
            .expect("owner token survived foreign deletion")
    );
    assert!(
        owner
            .servers
            .delete(&owner.tenant, &server.id)
            .await
            .expect("authorized removal")
    );
    assert!(
        !exists(&owner.tenant)
            .await
            .expect("deleted server must leave no token")
    );
    assert!(
        exists(&other.tenant)
            .await
            .expect("same key in another tenant is independent")
    );
    assert!(
        !owner
            .servers
            .delete(&owner.tenant, &server.id)
            .await
            .expect("repeat removal")
    );
    other.cleanup().await;
    owner.cleanup().await;
}
