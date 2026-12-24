//! Headless self-hosted Postgres-backed `ak_...` API key proof against live Rauthy `0.38.5`.

use afd_db::test_util::mint_id;
use axum::http::StatusCode;
use serde_json::{Value, json};

use super::client::{ClientSpec, Rauthy};
use super::daemon::{RauthyDaemon, own_database};

async fn mint_and_list_api_key(daemon: &RauthyDaemon, id_token: &str) -> (String, String) {
    let created = daemon
        .client
        .post(format!("{}/v1/api-keys", daemon.base))
        .bearer_auth(id_token)
        .json(&json!({ "key_name": "selfhost-ci" }))
        .send()
        .await
        .expect("POST /v1/api-keys");
    assert_eq!(created.status(), StatusCode::CREATED);
    let key_json: Value = created.json().await.expect("api key JSON");
    let key_id = key_json
        .get("id")
        .and_then(Value::as_str)
        .expect("key id")
        .to_owned();
    let key_secret = key_json
        .get("key")
        .and_then(Value::as_str)
        .expect("ak_ secret")
        .to_owned();
    assert!(key_secret.starts_with("ak_"));

    let listed = daemon
        .client
        .get(format!("{}/v1/api-keys", daemon.base))
        .bearer_auth(&key_secret)
        .send()
        .await
        .expect("GET /v1/api-keys");
    assert_eq!(listed.status(), StatusCode::OK);
    let list_json: Value = listed.json().await.expect("api key list JSON");
    assert!(
        list_json
            .get("items")
            .and_then(Value::as_array)
            .is_some_and(|items| items
                .iter()
                .any(|row| row.get("id").and_then(Value::as_str) == Some(key_id.as_str())))
    );
    (key_id, key_secret)
}

async fn verify_revoke_and_delete(
    daemon: &RauthyDaemon,
    id_token: &str,
    key_id: &str,
    key_secret: &str,
) {
    let me = daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(key_secret)
        .send()
        .await
        .expect("GET /v1/users/me with ak_");
    assert_eq!(me.status(), StatusCode::OK);

    let revoked = daemon
        .client
        .patch(format!("{}/v1/api-keys/{key_id}", daemon.base))
        .bearer_auth(key_secret)
        .json(&json!({ "active": false }))
        .send()
        .await
        .expect("PATCH api key");
    assert_eq!(revoked.status(), StatusCode::OK);

    let after_revoke = daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(key_secret)
        .send()
        .await
        .expect("GET /v1/users/me after revoke");
    assert_eq!(after_revoke.status(), StatusCode::UNAUTHORIZED);
    let revoke_err: Value = after_revoke.json().await.expect("revoked problem JSON");
    assert_eq!(
        revoke_err.get("error_code").and_then(Value::as_str),
        Some(af_core::error_code::APIKEY_REVOKED.as_str())
    );

    let deleted = daemon
        .client
        .delete(format!("{}/v1/api-keys/{key_id}", daemon.base))
        .bearer_auth(id_token)
        .send()
        .await
        .expect("DELETE api key");
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rauthy_self_hosted_postgres_api_keys_end_to_end() {
    let rauthy = Rauthy::from_lane().await;
    let discovery = rauthy.discovery().await;
    let issuer = discovery
        .get("issuer")
        .and_then(Value::as_str)
        .expect("issuer");
    let client_id = format!("af_ak_{}", mint_id().as_str().replace('-', ""));
    let cli = rauthy
        .create_client(&ClientSpec {
            id: client_id,
            confidential: false,
            alg: "EdDSA",
            flows: &["password", "refresh_token"],
            scopes: &["openid", "profile", "email"],
            default_scopes: &["openid", "profile", "email"],
            allowed_resources: &[],
            lifetime_secs: 60,
        })
        .await;
    let user = rauthy.create_verified_user("apikey").await;
    let daemon = RauthyDaemon::start(
        own_database().await,
        &[("OIDC_ISSUER", issuer), ("OIDC_CLIENT_ID", &cli.id)],
        None,
    )
    .await;

    let (status, tokens) = rauthy
        .password_tokens(&cli.id, &user, "openid profile email")
        .await;
    assert_eq!(status, StatusCode::OK);
    let id_token = tokens
        .get("id_token")
        .and_then(Value::as_str)
        .expect("id_token");

    let (key_id, key_secret) = mint_and_list_api_key(&daemon, id_token).await;
    verify_revoke_and_delete(&daemon, id_token, &key_id, &key_secret).await;

    rauthy.delete_user(&user.id).await;
    rauthy.delete_client(&cli.id).await;
    daemon.shutdown().await;
}
