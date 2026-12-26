//! Real Rauthy `0.38.5` outage proofs: fail-fast startup refusal when Rauthy
//! is down at boot, and bounded stale-grace serving during a mid-run outage.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use afd_auth::verifier::VerifyError;
use afd_db::test_util::mint_id;
use agentsfleetd::error::BootFailure;
use agentsfleetd::identity::Timing;
use axum::Router;
use axum::http::StatusCode;
use axum::routing::get;
use serde_json::Value;

use super::client::{ClientSpec, Rauthy};
use super::daemon::{RauthyDaemon, own_database};

async fn start_toggleable_jwks_proxy(
    http: reqwest::Client,
    upstream: String,
    online: Arc<AtomicBool>,
) -> (String, tokio::task::JoinHandle<std::io::Result<()>>) {
    let app = Router::new().route(
        "/oidc/certs",
        get(move || {
            let online = Arc::clone(&online);
            let upstream = upstream.clone();
            let http = http.clone();
            async move {
                if !online.load(Ordering::SeqCst) {
                    return (StatusCode::SERVICE_UNAVAILABLE, "outage".to_owned());
                }
                let body = http
                    .get(&upstream)
                    .send()
                    .await
                    .expect("upstream certs")
                    .text()
                    .await
                    .expect("certs text");
                (StatusCode::OK, body)
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("proxy bind");
    let url = format!(
        "http://{}/oidc/certs",
        listener.local_addr().expect("proxy addr")
    );
    let task = tokio::spawn(async move { axum::serve(listener, app).await });
    (url, task)
}

async fn assert_boot_refuses_when_rauthy_unreachable() {
    let closed = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("ephemeral port");
    let dead_issuer = format!("http://{}/auth/v1/", closed.local_addr().expect("addr"));
    drop(closed);
    let (boot_err, failed_lane) = RauthyDaemon::try_start(
        own_database().await,
        &[("OIDC_ISSUER", dead_issuer.as_str())],
        None,
    )
    .await
    .expect_err("Rauthy down at boot must refuse startup");
    assert!(matches!(
        boot_err,
        BootFailure::Identity(VerifyError::KeySetUnavailable)
    ));
    failed_lane.cleanup().await;
}

/// What the daemon answers the person `id_token` names about themself.
async fn me(daemon: &RauthyDaemon, id_token: &str) -> reqwest::Response {
    daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(id_token)
        .send()
        .await
        .expect("the daemon answers")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rauthy_down_at_boot_refuses_and_mid_run_outage_honors_stale_grace() {
    let rauthy = Rauthy::from_lane().await;
    let discovery = rauthy.discovery().await;
    let issuer = discovery
        .get("issuer")
        .and_then(Value::as_str)
        .expect("issuer");
    let real_jwks_uri = discovery
        .get("jwks_uri")
        .and_then(Value::as_str)
        .expect("jwks_uri")
        .to_owned();

    assert_boot_refuses_when_rauthy_unreachable().await;

    let online = Arc::new(AtomicBool::new(true));
    let (proxy_jwks, proxy_task) =
        start_toggleable_jwks_proxy(rauthy.client.clone(), real_jwks_uri, Arc::clone(&online))
            .await;

    let client_id = format!("af_out_{}", mint_id().as_str().replace('-', ""));
    let cli = rauthy
        .create_client(&ClientSpec {
            id: client_id,
            confidential: false,
            alg: "EdDSA",
            flows: &["password"],
            scopes: &["openid", "profile", "email"],
            default_scopes: &["openid", "profile", "email"],
            allowed_resources: &[],
            lifetime_secs: 60,
        })
        .await;
    let user = rauthy.create_verified_user("outage").await;
    let timing = Timing {
        key_set_ttl: Duration::from_secs(1),
        key_set_stale_grace: Duration::from_secs(2),
        key_set_refresh_min_interval: Duration::ZERO,
        ..Timing::default()
    };
    let daemon = RauthyDaemon::start(
        own_database().await,
        &[
            ("OIDC_ISSUER", issuer),
            ("OIDC_JWKS_URL", proxy_jwks.as_str()),
            ("OIDC_CLIENT_ID", &cli.id),
        ],
        Some(timing),
    )
    .await;

    let (st, tok_json) = rauthy
        .password_tokens(&cli.id, &user, "openid profile email")
        .await;
    assert_eq!(st, StatusCode::OK);
    let id_token = tok_json
        .get("id_token")
        .and_then(Value::as_str)
        .expect("id_token");

    // The login may outlast the key set's TTL, so the daemon reads the keys again
    // while the endpoint is still up and the grace starts from here.
    let before_outage = me(&daemon, id_token).await;
    assert_eq!(before_outage.status(), StatusCode::OK);

    // Flip JWKS endpoint offline; cached real Rauthy keys still serve inside stale grace.
    online.store(false, Ordering::SeqCst);
    let inside_grace = me(&daemon, id_token).await;
    assert_eq!(inside_grace.status(), StatusCode::OK);

    // Wait past TTL (1s) + stale grace (2s); daemon answers 503 UZ-AUTH-004.
    tokio::time::sleep(Duration::from_millis(3200)).await;
    let past_grace = me(&daemon, id_token).await;
    assert_eq!(past_grace.status(), StatusCode::SERVICE_UNAVAILABLE);
    let err_body: Value = past_grace.json().await.expect("problem JSON");
    assert_eq!(
        err_body.get("error_code").and_then(Value::as_str),
        Some("UZ-AUTH-004")
    );

    proxy_task.abort();
    rauthy.delete_user(&user.id).await;
    rauthy.delete_client(&cli.id).await;
    daemon.shutdown().await;
}
