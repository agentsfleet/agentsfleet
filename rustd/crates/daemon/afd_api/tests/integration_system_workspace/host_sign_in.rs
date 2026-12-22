//! Several sign-ins on one host, beside one another and beside a connected
//! app, and fail-closed `Unplaceable` vault rows.

use afd_auth::scope::{Scope, ScopeSet};
use afd_db::test_util::{InstallSeed, mint_id};
use afd_vault::{Kind, SecretBody, SecretName};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::harness::{self, json_body, send};

use super::Fixture;

#[tokio::test]
async fn integration_two_custom_secrets_sign_in_to_one_host() {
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

    let second = send(
        &router,
        Method::POST,
        &secrets,
        Some(&f.token),
        r#"{"name":"grafana-b","kind":"custom_secret","data":{"token":"tok-b","host":"grafana.example.com"}}"#,
    )
    .await;
    assert_eq!(second.status(), StatusCode::CREATED);

    let listed = json_body(send(&router, Method::GET, &secrets, Some(&f.token), "").await).await;
    let hosts: Vec<&Value> = listed
        .get("secrets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|row| row.get("host"))
        .collect();
    assert_eq!(hosts, [&json!("grafana.example.com"); 2]);

    // The field that swapped one holder for another is gone with the rule.
    let replacing = send(
        &router,
        Method::POST,
        &secrets,
        Some(&f.token),
        r#"{"name":"grafana-c","kind":"custom_secret","replaces":"grafana-a","data":{"token":"tok-c","host":"grafana.example.com"}}"#,
    )
    .await;
    assert_eq!(replacing.status(), StatusCode::BAD_REQUEST);
    let replacing_body = json_body(replacing).await;
    assert!(
        replacing_body
            .get("error_code")
            .and_then(Value::as_str)
            .is_some(),
        "bad request carries a typed error_code: {replacing_body}"
    );
    f.cleanup().await;
}

#[tokio::test]
async fn integration_a_secret_beside_a_connected_app_and_unplaceable_rows() {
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

    let beside = send(
        &router,
        Method::POST,
        &secrets,
        Some(&f.token),
        r#"{"name":"my-linear","kind":"custom_secret","data":{"token":"t","host":"api.linear.app"}}"#,
    )
    .await;
    assert_eq!(beside.status(), StatusCode::CREATED);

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
