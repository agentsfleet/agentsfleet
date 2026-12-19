//! Host uniqueness (`UZ-VAULT-007`), atomic `replaces`, connected-app host
//! conflicts, and fail-closed `Unplaceable` vault rows.

use af_core::error_code;
use afd_auth::scope::{Scope, ScopeSet};
use afd_db::test_util::{FleetSeed, GrantSeed, InstallSeed, mint_id};
use afd_vault::{Kind, SecretBody, SecretName};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::harness::{self, json_body, send};

use super::{Fixture, code};

#[tokio::test]
async fn integration_custom_secret_host_uniqueness_and_validation() {
    let f = Fixture::create().await;
    let router = f.router(ScopeSet::from_scopes(&Scope::ALL), true);
    let secrets = format!("/v1/workspaces/{}/secrets", f.tenant_ws);

    let created = send(
        &router,
        Method::POST,
        &secrets,
        Some(&f.token),
        r#"{"name":"grafana-a","kind":"custom_secret","data":{"token":"tok-a","host":"https://GRAFANA.Example.com:8443/v1"}}"#,
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);

    let listed = json_body(send(&router, Method::GET, &secrets, Some(&f.token), "").await).await;
    let row = listed
        .get("secrets")
        .and_then(Value::as_array)
        .and_then(|rows| rows.first())
        .expect("listed secret row");
    assert_eq!(row.get("host"), Some(&json!("grafana.example.com")));
    assert_eq!(row.get("shape"), Some(&json!("token")));

    let conflict = send(
        &router,
        Method::POST,
        &secrets,
        Some(&f.token),
        r#"{"name":"grafana-b","kind":"custom_secret","data":{"token":"tok-b","host":"grafana.example.com"}}"#,
    )
    .await;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    let doc = json_body(conflict).await;
    assert_eq!(code(&doc), Some(error_code::SECRET_HOST_TAKEN.as_str()));
    assert_eq!(doc.get("current_state"), Some(&json!("host_held")));
    assert!(
        doc.get("detail")
            .and_then(Value::as_str)
            .is_some_and(|d| d.contains("grafana-a"))
    );

    let same = send(
        &router,
        Method::POST,
        &secrets,
        Some(&f.token),
        r#"{"name":"grafana-a","kind":"custom_secret","replaces":"grafana-a","data":{"token":"tok-b","host":"grafana.example.com"}}"#,
    )
    .await;
    assert_eq!(same.status(), StatusCode::BAD_REQUEST);
    let wrong = send(
        &router,
        Method::POST,
        &secrets,
        Some(&f.token),
        r#"{"name":"grafana-b","kind":"custom_secret","replaces":"ghost","data":{"token":"tok-b","host":"grafana.example.com"}}"#,
    )
    .await;
    assert_eq!(wrong.status(), StatusCode::CONFLICT);
    f.cleanup().await;
}

#[tokio::test]
async fn integration_custom_secret_replaces_migrates_mcp_and_revoked_grants() {
    let f = Fixture::create().await;
    let router = f.router(ScopeSet::from_scopes(&Scope::ALL), true);
    let secrets = format!("/v1/workspaces/{}/secrets", f.tenant_ws);

    let created = send(
        &router,
        Method::POST,
        &secrets,
        Some(&f.token),
        r#"{"name":"grafana-a","kind":"custom_secret","data":{"token":"tok-a","host":"grafana.example.com"}}"#,
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);

    let fleet_id = mint_id();
    let mcp_id = mint_id();
    let mut conn = f.database.acquire().await.expect("conn");
    FleetSeed::new(&fleet_id, &f.tenant_ws, &f.tenant, "active")
        .name("grafana-watcher")
        .insert(&mut *conn)
        .await
        .expect("fleet");
    GrantSeed::new(&fleet_id, "grafana-a", "secret", "revoked")
        .insert(&mut *conn)
        .await
        .expect("revoked grant");
    sqlx::query(
        "INSERT INTO connector.mcp_servers \
         (id, workspace_id, name, display_name, endpoint_url, auth_kind, secret_name, enabled, probe_status, resource_version, created_at, updated_at) \
         VALUES ($1, $2, 'graf', 'Grafana', 'https://grafana.example.com/mcp', 'bearer_secret', 'grafana-a', true, '{\"tool_count\":0}'::jsonb, 1, now(), now())",
    )
    .bind(&mcp_id)
    .bind(&f.tenant_ws)
    .execute(&mut *conn)
    .await
    .expect("mcp");
    drop(conn);

    let replaced = send(
        &router,
        Method::POST,
        &secrets,
        Some(&f.token),
        r#"{"name":"grafana-b","kind":"custom_secret","replaces":"grafana-a","data":{"token":"tok-b","host":"grafana.example.com"}}"#,
    )
    .await;
    assert_eq!(replaced.status(), StatusCode::CREATED);

    let mut conn = f.database.acquire().await.expect("conn");
    let mcp_secret: String =
        sqlx::query_scalar("SELECT secret_name FROM connector.mcp_servers WHERE id = $1")
            .bind(&mcp_id)
            .fetch_one(&mut *conn)
            .await
            .expect("mcp secret");
    assert_eq!(mcp_secret, "grafana-b");
    let revoked_carried: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM connector.integration_grants \
         WHERE fleet_id = $1 AND service = 'grafana-b' AND status = 'revoked'",
    )
    .bind(&fleet_id)
    .fetch_one(&mut *conn)
    .await
    .expect("revoked count");
    assert_eq!(revoked_carried, 1);
    drop(conn);
    f.cleanup().await;
}

#[tokio::test]
async fn integration_connected_app_host_conflict_and_unplaceable_rows() {
    let f = Fixture::create().await;
    let router = f.router(ScopeSet::from_scopes(&Scope::ALL), true);
    let secrets = format!("/v1/workspaces/{}/secrets", f.tenant_ws);

    let raw = serde_json::value::RawValue::from_string(
        r#"{"integration":"linear","refresh_token":"lin-ref"}"#.to_owned(),
    )
    .expect("raw");
    harness::vault(f.database.clone())
        .create(
            &f.tenant_ws,
            &SecretName::parse("linear").expect("name"),
            &SecretBody::parse(&raw, Kind::Connection).expect("body"),
            afd_db::test_util::SEEDED_AT,
        )
        .await
        .expect("linear handle");
    let mut conn = f.database.acquire().await.expect("conn");
    InstallSeed::new("linear", &format!("L{}", mint_id()), &f.tenant_ws)
        .insert(&mut *conn)
        .await
        .expect("linear install");

    let linear_conflict = send(
        &router,
        Method::POST,
        &secrets,
        Some(&f.token),
        r#"{"name":"my-linear","kind":"custom_secret","data":{"token":"t","host":"api.linear.app"}}"#,
    )
    .await;
    assert_eq!(linear_conflict.status(), StatusCode::CONFLICT);
    assert_eq!(
        code(&json_body(linear_conflict).await),
        Some(error_code::SECRET_HOST_TAKEN.as_str())
    );

    let created = send(
        &router,
        Method::POST,
        &secrets,
        Some(&f.token),
        r#"{"name":"corrupt-row","kind":"custom_secret","data":{"token":"t","host":"corrupt.example.com"}}"#,
    )
    .await;
    assert_eq!(created.status(), StatusCode::CREATED);
    sqlx::query(
        "UPDATE vault.secrets SET meta_kind = 'corrupt_unknown' \
         WHERE workspace_id = $1 AND key_name = 'corrupt-row'",
    )
    .bind(&f.tenant_ws)
    .execute(&mut *conn)
    .await
    .expect("corrupt kind");
    drop(conn);

    let safe_list = send(&router, Method::GET, &secrets, Some(&f.token), "").await;
    assert_eq!(safe_list.status(), StatusCode::OK);
    let safe_doc = json_body(safe_list).await;
    let corrupt_row = safe_doc
        .get("secrets")
        .and_then(Value::as_array)
        .expect("secrets")
        .iter()
        .find(|s| s.get("name") == Some(&json!("corrupt-row")))
        .expect("row still lists");
    assert_eq!(corrupt_row.get("kind"), Some(&json!("unplaceable")));
    f.cleanup().await;
}
