//! Real Rauthy `0.38.5` lifecycle proofs: disabled user and deleted client,
//! expired token + refresh, and live signing-key rotation (`rotate_jwk`).

use std::time::Duration;

use afd_db::test_util::mint_id;
use agentsfleetd::identity::Timing;
use axum::http::StatusCode;
use serde_json::Value;

use super::client::{ClientSpec, Rauthy};
use super::daemon::{RauthyDaemon, jwt_header, own_database};

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rauthy_disabled_user_and_deleted_client_block_refresh() {
    let rauthy = Rauthy::from_lane().await;
    let discovery = rauthy.discovery().await;
    let issuer = discovery
        .get("issuer")
        .and_then(Value::as_str)
        .expect("issuer");
    let client_id = format!("af_dis_{}", mint_id().as_str().replace('-', ""));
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
    let user = rauthy.create_verified_user("disable").await;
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
    let refresh_token = tokens
        .get("refresh_token")
        .and_then(Value::as_str)
        .expect("refresh_token");

    let before = daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(id_token)
        .send()
        .await
        .expect("GET /v1/users/me");
    assert_eq!(before.status(), StatusCode::OK);

    // Disabling the user in Rauthy blocks refresh immediately; pins the stateless pre-expiry JWT window.
    rauthy.disable_user(&user).await;
    let (ref_status, _) = rauthy.refresh_tokens(&cli.id, refresh_token).await;
    assert!(
        ref_status == StatusCode::BAD_REQUEST || ref_status == StatusCode::UNAUTHORIZED,
        "disabled user cannot refresh: {ref_status}"
    );
    let pre_expiry = daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(id_token)
        .send()
        .await
        .expect("stateless JWT window check");
    assert_eq!(
        pre_expiry.status(),
        StatusCode::OK,
        "documented stateless JWT window holds until exp without introspection"
    );

    // Deleting a client blocks refresh immediately.
    let user2 = rauthy.create_verified_user("delcli").await;
    let disposable_id = format!("af_del_{}", mint_id().as_str().replace('-', ""));
    let disposable = rauthy
        .create_client(&ClientSpec {
            id: disposable_id,
            confidential: false,
            alg: "EdDSA",
            flows: &["password", "refresh_token"],
            scopes: &["openid", "profile", "email"],
            default_scopes: &["openid", "profile", "email"],
            allowed_resources: &[],
            lifetime_secs: 60,
        })
        .await;
    let (s2, t2) = rauthy
        .password_tokens(&disposable.id, &user2, "openid profile email")
        .await;
    assert_eq!(s2, StatusCode::OK);
    let rt2 = t2
        .get("refresh_token")
        .and_then(Value::as_str)
        .expect("refresh_token");
    rauthy.delete_client(&disposable.id).await;
    let (del_ref_status, _) = rauthy.refresh_tokens(&disposable.id, rt2).await;
    assert_eq!(
        del_ref_status,
        StatusCode::NOT_FOUND,
        "deleted client cannot refresh: {del_ref_status}"
    );

    rauthy.delete_user(&user.id).await;
    rauthy.delete_user(&user2.id).await;
    rauthy.delete_client(&cli.id).await;
    daemon.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rauthy_expired_token_rejected_and_refresh_admitted() {
    let rauthy = Rauthy::from_lane().await;
    let discovery = rauthy.discovery().await;
    let issuer = discovery
        .get("issuer")
        .and_then(Value::as_str)
        .expect("issuer");
    let client_id = format!("af_exp_{}", mint_id().as_str().replace('-', ""));
    let cli = rauthy
        .create_client(&ClientSpec {
            id: client_id,
            confidential: false,
            alg: "EdDSA",
            flows: &["password", "refresh_token"],
            scopes: &["openid", "profile", "email"],
            default_scopes: &["openid", "profile", "email"],
            allowed_resources: &[],
            lifetime_secs: 10,
        })
        .await;
    let user = rauthy.create_verified_user("expiry").await;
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
    let expired_id_token = tokens
        .get("id_token")
        .and_then(Value::as_str)
        .expect("id_token");
    let refresh_token = tokens
        .get("refresh_token")
        .and_then(Value::as_str)
        .expect("refresh_token");

    let live = daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(expired_id_token)
        .send()
        .await
        .expect("GET /v1/users/me live");
    assert_eq!(live.status(), StatusCode::OK);

    // Wait past Rauthy's 10s token lifetime (JwksVerifier enforces zero clock skew).
    tokio::time::sleep(Duration::from_secs(11)).await;

    let stale = daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(expired_id_token)
        .send()
        .await
        .expect("GET /v1/users/me expired");
    assert_eq!(stale.status(), StatusCode::UNAUTHORIZED);
    let stale_body: Value = stale.json().await.expect("problem JSON");
    assert_eq!(
        stale_body.get("error_code").and_then(Value::as_str),
        Some("UZ-AUTH-003")
    );

    let (ref_status, refreshed) = rauthy.refresh_tokens(&cli.id, refresh_token).await;
    assert_eq!(ref_status, StatusCode::OK, "refresh succeeds: {refreshed}");
    let fresh_id = refreshed
        .get("id_token")
        .and_then(Value::as_str)
        .expect("fresh id_token");
    let admitted = daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(fresh_id)
        .send()
        .await
        .expect("GET /v1/users/me fresh");
    assert_eq!(admitted.status(), StatusCode::OK);

    rauthy.delete_user(&user.id).await;
    rauthy.delete_client(&cli.id).await;
    daemon.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rauthy_live_signing_key_rotation_admits_new_kid() {
    let (rauthy, _alone) = Rauthy::to_rotate().await;
    let discovery = rauthy.discovery().await;
    let issuer = discovery
        .get("issuer")
        .and_then(Value::as_str)
        .expect("issuer");
    let client_id = format!("af_rot_{}", mint_id().as_str().replace('-', ""));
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
    let user = rauthy.create_verified_user("rotate").await;
    let timing = Timing {
        key_set_refresh_min_interval: Duration::ZERO,
        ..Timing::default()
    };
    let daemon = RauthyDaemon::start(
        own_database().await,
        &[("OIDC_ISSUER", issuer), ("OIDC_CLIENT_ID", &cli.id)],
        Some(timing),
    )
    .await;

    let (s1, t1) = rauthy
        .password_tokens(&cli.id, &user, "openid profile email")
        .await;
    assert_eq!(s1, StatusCode::OK);
    let tok1 = t1.get("id_token").and_then(Value::as_str).expect("tok1");
    let kid1 = jwt_header(tok1)
        .get("kid")
        .and_then(Value::as_str)
        .expect("kid1")
        .to_owned();
    let r1 = daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(tok1)
        .send()
        .await
        .expect("pre-rotation request");
    assert_eq!(r1.status(), StatusCode::OK);

    // Trigger live key rotation inside Rauthy while agentsfleetd stays running.
    rauthy.rotate_jwk().await;

    let mut tok2 = String::new();
    for _ in 0..10 {
        let (s2, t2) = rauthy
            .password_tokens(&cli.id, &user, "openid profile email")
            .await;
        assert_eq!(s2, StatusCode::OK);
        let candidate = t2.get("id_token").and_then(Value::as_str).expect("tok2");
        if jwt_header(candidate).get("kid").and_then(Value::as_str) != Some(kid1.as_str()) {
            tok2 = candidate.to_owned();
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    assert!(
        !tok2.is_empty(),
        "Rauthy signed with a new kid after rotate_jwk"
    );

    let r2 = daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(&tok2)
        .send()
        .await
        .expect("post-rotation request");
    assert_eq!(r2.status(), StatusCode::OK);

    rauthy.delete_user(&user.id).await;
    rauthy.delete_client(&cli.id).await;
    daemon.shutdown().await;
}
