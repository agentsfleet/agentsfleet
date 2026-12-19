//! Security regression tests for `PUT /secrets` workspace-role kind fences,
//! `404` precedence over connected-app host conflict, and `PUT`-accurate conflict
//! messaging.

use af_core::error_code;
use afd_auth::scope::{Scope, ScopeSet};
use afd_vault::{Kind, SecretBody, SecretName};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::harness::{self, json_body, send};

use super::{Fixture, code};

#[tokio::test]
async fn integration_put_secret_enforces_workspace_role_kind_fences() {
    let f = Fixture::create().await;
    let vault = harness::vault(f.database.clone());
    let now = af_core::clock::now();

    let misplaced_platform = SecretBody::parse(
        serde_json::value::RawValue::from_string(r#"{"token":"orig-platform"}"#.to_owned())
            .expect("raw")
            .as_ref(),
        Kind::PlatformKey,
    )
    .expect("platform body");
    vault
        .create(
            &f.tenant_ws,
            &SecretName::parse("app-pushover").expect("name"),
            &misplaced_platform,
            now,
        )
        .await
        .expect("seed misplaced platform_key");

    let misplaced_custom = SecretBody::parse(
        serde_json::value::RawValue::from_string(
            r#"{"token":"orig-custom","host":"sys.leak.test"}"#.to_owned(),
        )
        .expect("raw")
        .as_ref(),
        Kind::CustomSecret,
    )
    .expect("custom body");
    vault
        .create(
            &f.system_ws,
            &SecretName::parse("stray-custom").expect("name"),
            &misplaced_custom,
            now,
        )
        .await
        .expect("seed misplaced custom_secret");

    // Tenant caller WITHOUT platform-key:admin attempts PUT on misplaced platform_key.
    let tenant_only = f.router(
        ScopeSet::from_scopes(&[Scope::SecretRead, Scope::SecretWrite]),
        true,
    );
    let refused_tenant_put = send(
        &tenant_only,
        Method::PUT,
        &format!("/v1/workspaces/{}/secrets/app-pushover", f.tenant_ws),
        Some(&f.token),
        r#"{"data":{"token":"overwritten"}}"#,
    )
    .await;
    assert_eq!(refused_tenant_put.status(), StatusCode::BAD_REQUEST);
    let opened = vault
        .load(
            &f.tenant_ws,
            &SecretName::parse("app-pushover").expect("name"),
        )
        .await
        .expect("load")
        .expect("row still present");
    assert!(
        std::str::from_utf8(opened.expose())
            .expect("utf8")
            .contains("orig-platform"),
        "misplaced platform_key must remain untouched"
    );

    // Admin caller WITH platform-key:admin attempts PUT on misplaced custom_secret in system workspace.
    let admin = f.router(ScopeSet::from_scopes(&Scope::ALL), true);
    let refused_sys_put = send(
        &admin,
        Method::PUT,
        &format!("/v1/workspaces/{}/secrets/stray-custom", f.system_ws),
        Some(&f.token),
        r#"{"data":{"token":"new-val","host":"sys.leak.test"}}"#,
    )
    .await;
    assert_eq!(refused_sys_put.status(), StatusCode::BAD_REQUEST);

    f.cleanup().await;
}

#[tokio::test]
async fn integration_put_secret_preserves_404_precedence_and_gives_put_accurate_conflict() {
    let f = Fixture::create().await;
    let vault = harness::vault(f.database.clone());
    let now = af_core::clock::now();
    let admin = f.router(ScopeSet::from_scopes(&Scope::ALL), true);

    let gh_conn = SecretBody::parse(
        serde_json::value::RawValue::from_string(
            r#"{"integration":"github","installation_id":42}"#.to_owned(),
        )
        .expect("raw")
        .as_ref(),
        Kind::Connection,
    )
    .expect("github connection body");
    vault
        .create(
            &f.tenant_ws,
            &SecretName::parse("github").expect("name"),
            &gh_conn,
            now,
        )
        .await
        .expect("seed github connection");

    // Nonexistent secret targeting a connected app's host must return 404 UZ-VAULT-003 (not 409).
    let missing_put = send(
        &admin,
        Method::PUT,
        &format!("/v1/workspaces/{}/secrets/does-not-exist", f.tenant_ws),
        Some(&f.token),
        r#"{"data":{"token":"tok","host":"api.github.com"}}"#,
    )
    .await;
    assert_eq!(missing_put.status(), StatusCode::NOT_FOUND);
    assert_eq!(
        code(&json_body(missing_put).await),
        Some(error_code::SECRET_NOT_FOUND.as_str())
    );

    // PUT host conflict between two existing custom_secrets must not suggest `replaces:`.
    let secrets = format!("/v1/workspaces/{}/secrets", f.tenant_ws);
    for (name, host) in [
        ("svc-a", "a.put-conflict.test"),
        ("svc-b", "b.put-conflict.test"),
    ] {
        let res = send(
            &admin,
            Method::POST,
            &secrets,
            Some(&f.token),
            &json!({"name": name, "kind": "custom_secret", "data": {"token": "t", "host": host}})
                .to_string(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::CREATED);
    }
    let conflict = send(
        &admin,
        Method::PUT,
        &format!("{secrets}/svc-b"),
        Some(&f.token),
        r#"{"data":{"token":"t2","host":"a.put-conflict.test"}}"#,
    )
    .await;
    assert_eq!(conflict.status(), StatusCode::CONFLICT);
    let doc = json_body(conflict).await;
    assert_eq!(code(&doc), Some(error_code::SECRET_HOST_TAKEN.as_str()));
    let detail = doc
        .get("detail")
        .and_then(Value::as_str)
        .unwrap_or_default();
    assert!(
        detail.contains("svc-a"),
        "detail `{detail}` must name holder"
    );
    assert!(
        !detail.contains("replaces:"),
        "PUT 409 detail must not instruct passing replaces: `{detail}`"
    );

    // PUT on existing custom_secret targeting a connected app's host returns 409 naming the app.
    let put_connected = send(
        &admin,
        Method::PUT,
        &format!("{secrets}/svc-b"),
        Some(&f.token),
        r#"{"data":{"token":"t2","host":"api.github.com"}}"#,
    )
    .await;
    assert_eq!(put_connected.status(), StatusCode::CONFLICT);
    let doc = json_body(put_connected).await;
    assert_eq!(code(&doc), Some(error_code::SECRET_HOST_TAKEN.as_str()));

    assert_connector_and_delete_fences(&f, &admin, &secrets).await;
    f.cleanup().await;
}

async fn assert_connector_and_delete_fences(f: &Fixture, admin: &axum::Router, secrets: &str) {
    // POST with replaces targeting an unheld host answers 409 "retry without replaces".
    let missed_replace = send(
        admin,
        Method::POST,
        secrets,
        Some(&f.token),
        r#"{"name":"svc-c","kind":"custom_secret","data":{"token":"t","host":"unheld.example.test"},"replaces":"nobody"}"#,
    )
    .await;
    assert_eq!(missed_replace.status(), StatusCode::CONFLICT);
    let doc = json_body(missed_replace).await;
    assert_eq!(code(&doc), Some(error_code::SECRET_HOST_TAKEN.as_str()));

    // Empty PUT body returns 400.
    let empty_put = send(
        admin,
        Method::PUT,
        &format!("{secrets}/svc-b"),
        Some(&f.token),
        "",
    )
    .await;
    assert_eq!(empty_put.status(), StatusCode::BAD_REQUEST);

    // When a connector is NOT connected (Linear), POST and PUT for its host succeed,
    // and then connecting Linear refuses with 409 naming the holding secret.
    let post_linear = send(
        admin,
        Method::POST,
        secrets,
        Some(&f.token),
        r#"{"name":"lin-tok","kind":"custom_secret","data":{"token":"t1","host":"api.linear.app"}}"#,
    )
    .await;
    assert_eq!(post_linear.status(), StatusCode::CREATED);
    let put_linear = send(
        admin,
        Method::PUT,
        &format!("{secrets}/lin-tok"),
        Some(&f.token),
        r#"{"data":{"token":"t2","host":"api.linear.app"}}"#,
    )
    .await;
    assert_eq!(put_linear.status(), StatusCode::OK);
    let connect_linear = send(
        admin,
        Method::POST,
        &format!("/v1/workspaces/{}/connectors/linear/connect", f.tenant_ws),
        Some(&f.token),
        "",
    )
    .await;
    assert_eq!(connect_linear.status(), StatusCode::CONFLICT);
    let doc = json_body(connect_linear).await;
    assert_eq!(code(&doc), Some(error_code::SECRET_HOST_TAKEN.as_str()));

    // DELETE in system workspace without platform-key:admin returns 403.
    let tenant_only = f.router(
        ScopeSet::from_scopes(&[Scope::SecretRead, Scope::SecretWrite]),
        true,
    );
    let forbidden_del = send(
        &tenant_only,
        Method::DELETE,
        &format!("/v1/workspaces/{}/secrets/app-pushover", f.system_ws),
        Some(&f.token),
        "",
    )
    .await;
    assert_eq!(forbidden_del.status(), StatusCode::FORBIDDEN);
}
