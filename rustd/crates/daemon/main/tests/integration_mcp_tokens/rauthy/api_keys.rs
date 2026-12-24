//! Headless self-hosted Postgres-backed `ak_...` API key proof against live Rauthy `0.38.5`.

use afd_db::test_util::mint_id;
use axum::http::StatusCode;
use serde_json::{Value, json};

use super::client::{ClientSpec, Rauthy};
use super::daemon::{RauthyDaemon, own_database};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rauthy_self_hosted_postgres_api_keys_end_to_end() {
    let rauthy = Rauthy::from_lane();
    let discovery = rauthy.discovery().await;
    let issuer = discovery
        .get("issuer")
        .and_then(Value::as_str)
        .expect("issuer");
    let client_id = format!("af_ak_{}", mint_id().as_str().replace('-', ""));
    let cli = rauthy
        .create_client(&ClientSpec {
            id: client_id.clone(),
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

    // Mint an ak_... key via POST /v1/api-keys (JIT bootstraps user + stores hash in Postgres).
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
    let key_id = key_json.get("id").and_then(Value::as_str).expect("key id");
    let key_secret = key_json
        .get("key")
        .and_then(Value::as_str)
        .expect("ak_ secret");
    assert!(key_secret.starts_with("ak_"));

    // Authenticate solely with Bearer ak_... on tenant REST routes.
    let me = daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(key_secret)
        .send()
        .await
        .expect("GET /v1/users/me with ak_");
    assert_eq!(me.status(), StatusCode::OK);

    // Revoke in Postgres and confirm immediate cut-off.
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

    rauthy.delete_user(&user.id).await;
    rauthy.delete_client(&cli.id).await;
    daemon.shutdown().await;
}
