//! Real Rauthy `0.38.5` integration suites covering both hosted compatibility
//! and headless self-hosted mode (`IDENTITY_PROVIDER=rauthy`).

mod api_keys;
mod browser;
mod client;
mod daemon;
mod lane;
mod lifecycle;
mod outage;
mod self_hosted;
mod unseen_apps;

use axum::http::StatusCode;
use serde_json::Value;

use self::client::{COMPOSE_RS256_CLIENT, Rauthy};
use self::daemon::own_database;
use super::{RESOURCE, SERVED, fleets_in, list_fleets};
use crate::test_integration_cli_oauth_and_vault::sign_in::Harness;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_real_rauthy_token_is_admitted() {
    let rauthy = Rauthy::from_lane().await;
    let discovery = rauthy.discovery().await;
    let published = |name: &str| discovery.get(name).and_then(Value::as_str);
    let settings = [
        SERVED,
        ("OIDC_ISSUER", published("issuer").expect("an issuer")),
        ("OIDC_JWKS_URL", published("jwks_uri").expect("a key set")),
    ];
    rauthy.allow(COMPOSE_RS256_CLIENT, RESOURCE).await;
    let daemon = Harness::start_as(
        own_database().await,
        COMPOSE_RS256_CLIENT.to_owned(),
        &settings,
    )
    .await;

    let (status, issued) = rauthy
        .client_credentials_token(COMPOSE_RS256_CLIENT, &rauthy.secret, None, Some(RESOURCE))
        .await;
    assert_eq!(status, StatusCode::OK, "Rauthy issues MCP token: {issued}");
    let for_us = issued
        .get("access_token")
        .and_then(Value::as_str)
        .expect("access_token");
    let listed = list_fleets(&daemon, Some(for_us)).await;
    assert_eq!(listed.status(), StatusCode::OK);
    assert_eq!(fleets_in(listed).await, [daemon.fleet.as_str()]);

    let at_api = daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(for_us)
        .send()
        .await
        .expect("the daemon answers");
    assert_eq!(at_api.status(), StatusCode::UNAUTHORIZED, "issued for /mcp");

    let (status, unaddressed) = rauthy
        .client_credentials_token(COMPOSE_RS256_CLIENT, &rauthy.secret, None, None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let for_nobody = unaddressed
        .get("access_token")
        .and_then(Value::as_str)
        .expect("access_token");
    let refused = list_fleets(&daemon, Some(for_nobody)).await;
    assert_eq!(
        refused.status(),
        StatusCode::UNAUTHORIZED,
        "names no server"
    );
    daemon.shutdown().await;
}
