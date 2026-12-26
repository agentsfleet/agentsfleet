//! Headless self-hosted Rauthy `0.38.5` proofs (zero `CLERK_*` variables):
//! JIT account bootstrap, `EdDSA` tokens, scope narrowing, and disallowed resources.

use afd_db::test_util::mint_id;
use axum::http::StatusCode;
use axum::http::header::{ACCEPT, HOST, LOCATION};
use serde_json::{Value, json};

use super::client::{ClientSpec, Rauthy};
use super::daemon::{RauthyDaemon, jwt_header, own_database, seed_subject_fleet};
use crate::test_integration_mcp_tokens::{RESOURCE, SERVED, fleets_in};

/// Calls an MCP tool on a `RauthyDaemon`.
async fn call_mcp(
    daemon: &RauthyDaemon,
    token: &str,
    tool: &str,
    arguments: Value,
) -> reqwest::Response {
    daemon
        .client
        .post(format!("{}/mcp", daemon.base))
        .header(HOST, "mcp.fixture.test")
        .header(ACCEPT, "application/json, text/event-stream")
        .bearer_auth(token)
        .json(&json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": tool, "arguments": arguments },
        }))
        .send()
        .await
        .expect("POST /mcp")
}

async fn assert_disallowed_and_wrong_audience_resources_refused(
    rauthy: &Rauthy,
    daemon: &RauthyDaemon,
    client_id: &str,
    secret: &str,
    other_resource: &str,
    workspace_id: &str,
) {
    // Disallowed resource is rejected by Rauthy on both /oidc/authorize and /oidc/token.
    #[expect(
        clippy::disallowed_methods,
        reason = "no-redirect HTTP client inspects Rauthy's 302 error=invalid_target Location header"
    )]
    let no_redirect = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("no-redirect client");
    let authz = no_redirect
        .get(format!(
            "{}/oidc/authorize?client_id={}&redirect_uri=http%3A%2F%2F127.0.0.1%2Fcb&response_type=code&scope=openid%20fleet:read&code_challenge=E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM&code_challenge_method=S256&resource=https%3A%2F%2Fevil.example%2Fmcp",
            rauthy.base, client_id
        ))
        .send()
        .await
        .expect("GET /oidc/authorize");
    assert_eq!(authz.status(), StatusCode::FOUND);
    let loc = authz
        .headers()
        .get(LOCATION)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert!(
        loc.contains("error=invalid_target"),
        "unexpected redirect: {loc}"
    );

    let (bad_res_status, bad_res_body) = rauthy
        .client_credentials_token(
            client_id,
            secret,
            Some("fleet:read"),
            Some("https://evil.example/mcp"),
        )
        .await;
    assert_eq!(bad_res_status, StatusCode::BAD_REQUEST, "{bad_res_body}");

    // Token minted for a different allowed resource is refused by our daemon on /mcp.
    let (other_status, other_body) = rauthy
        .client_credentials_token(client_id, secret, Some("fleet:read"), Some(other_resource))
        .await;
    assert_eq!(other_status, StatusCode::OK, "{other_body}");
    let other_tok = other_body
        .get("access_token")
        .and_then(Value::as_str)
        .expect("access_token");
    let wrong_aud = call_mcp(
        daemon,
        other_tok,
        "list_fleets",
        json!({ "workspace_id": workspace_id }),
    )
    .await;
    assert_eq!(wrong_aud.status(), StatusCode::UNAUTHORIZED);
}

async fn assert_owner_secret_write_and_logout_revoke(
    rauthy: &Rauthy,
    daemon: &RauthyDaemon,
    client_id: &str,
    id_token: &str,
    refresh_token: &str,
) {
    let workspaces: Value = daemon
        .client
        .get(format!("{}/v1/tenants/me/workspaces", daemon.base))
        .bearer_auth(id_token)
        .send()
        .await
        .expect("GET workspaces")
        .json()
        .await
        .expect("workspaces JSON");
    let ws_id = workspaces
        .pointer("/items/0/id")
        .and_then(Value::as_str)
        .expect("workspace id");
    let created_secret = daemon
        .client
        .post(format!("{}/v1/workspaces/{ws_id}/secrets", daemon.base))
        .bearer_auth(id_token)
        .json(&json!({
            "name": "selfhost-secret",
            "kind": "custom_secret",
            "data": { "token": "tok-fixture", "host": "selfhost.example.net" },
        }))
        .send()
        .await
        .expect("POST secret");
    assert_eq!(created_secret.status(), StatusCode::CREATED);

    assert_eq!(
        rauthy.revoke_token(client_id, refresh_token).await,
        StatusCode::OK
    );
    let (refresh_status, _) = rauthy.refresh_tokens(client_id, refresh_token).await;
    assert_eq!(refresh_status, StatusCode::BAD_REQUEST);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rauthy_real_person_jit_bootstrap_cli_config_and_logout_revoke() {
    let rauthy = Rauthy::from_lane().await;
    let discovery = rauthy.discovery().await;
    let issuer = discovery
        .get("issuer")
        .and_then(Value::as_str)
        .expect("issuer");
    let client_id = format!("af_cli_{}", mint_id().as_str().replace('-', ""));
    let cli = rauthy
        .create_client(&ClientSpec {
            id: client_id.clone(),
            confidential: false,
            alg: "EdDSA",
            flows: &[
                "authorization_code",
                "refresh_token",
                "password",
                "urn:ietf:params:oauth:grant-type:device_code",
            ],
            scopes: &["openid", "profile", "email", "fleet:read", "fleet:write"],
            default_scopes: &["openid", "profile", "email"],
            allowed_resources: &[RESOURCE],
            lifetime_secs: 60,
        })
        .await;
    let user = rauthy.create_verified_user("jit").await;

    let daemon = RauthyDaemon::start(
        own_database().await,
        &[SERVED, ("OIDC_ISSUER", issuer), ("OIDC_CLIENT_ID", &cli.id)],
        None,
    )
    .await;

    let cli_cfg: Value = daemon
        .client
        .get(format!("{}/v1/auth/cli-config", daemon.base))
        .send()
        .await
        .expect("GET /v1/auth/cli-config")
        .json()
        .await
        .expect("cli-config JSON");
    assert_eq!(cli_cfg.get("issuer").and_then(Value::as_str), Some(issuer));
    assert_eq!(
        cli_cfg.get("client_id").and_then(Value::as_str),
        Some(cli.id.as_str())
    );

    let (status, tokens) = rauthy
        .password_tokens(&cli.id, &user, "openid profile email")
        .await;
    assert_eq!(status, StatusCode::OK, "real person login: {tokens}");
    let id_token = tokens
        .get("id_token")
        .and_then(Value::as_str)
        .expect("id_token");
    let refresh_token = tokens
        .get("refresh_token")
        .and_then(Value::as_str)
        .expect("refresh_token");
    assert_eq!(
        jwt_header(id_token).get("alg").and_then(Value::as_str),
        Some("EdDSA")
    );

    let me = daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(id_token)
        .send()
        .await
        .expect("GET /v1/users/me");
    assert_eq!(me.status(), StatusCode::OK);
    let me_body: Value = me.json().await.expect("me JSON");
    assert_eq!(
        me_body.get("email").and_then(Value::as_str),
        Some(user.email.as_str())
    );

    assert_owner_secret_write_and_logout_revoke(&rauthy, &daemon, &cli.id, id_token, refresh_token)
        .await;

    rauthy.delete_user(&user.id).await;
    rauthy.delete_client(&cli.id).await;
    daemon.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rauthy_eddsa_mcp_narrow_scope_and_disallowed_resource() {
    let rauthy = Rauthy::from_lane().await;
    let discovery = rauthy.discovery().await;
    let issuer = discovery
        .get("issuer")
        .and_then(Value::as_str)
        .expect("issuer");
    let other_resource = "https://other.fixture.test/mcp";
    let client_id = format!("af_ed_{}", mint_id().as_str().replace('-', ""));
    let created = rauthy
        .create_client(&ClientSpec {
            id: client_id.clone(),
            confidential: true,
            alg: "EdDSA",
            flows: &["authorization_code", "client_credentials"],
            scopes: &["openid", "fleet:read", "fleet:write"],
            default_scopes: &["fleet:read"],
            allowed_resources: &[RESOURCE, other_resource],
            lifetime_secs: 60,
        })
        .await;
    let secret = created.secret.as_deref().expect("client secret");

    let lane = own_database().await;
    let (_tenant, workspace, fleet) = seed_subject_fleet(&lane, &created.id).await;
    let daemon = RauthyDaemon::start(lane, &[SERVED, ("OIDC_ISSUER", issuer)], None).await;

    // Narrow EdDSA token carrying ONLY fleet:read admits list_fleets and refuses write.
    let (status, read_only) = rauthy
        .client_credentials_token(&created.id, secret, Some("fleet:read"), Some(RESOURCE))
        .await;
    assert_eq!(status, StatusCode::OK, "narrow EdDSA token: {read_only}");
    let read_token = read_only
        .get("access_token")
        .and_then(Value::as_str)
        .expect("access_token");
    assert_eq!(
        jwt_header(read_token).get("alg").and_then(Value::as_str),
        Some("EdDSA")
    );

    let listed = call_mcp(
        &daemon,
        read_token,
        "list_fleets",
        json!({ "workspace_id": workspace.as_str() }),
    )
    .await;
    assert_eq!(listed.status(), StatusCode::OK);
    assert_eq!(fleets_in(listed).await, [fleet.as_str()]);

    let blocked_write = call_mcp(
        &daemon,
        read_token,
        "post_fleet_message",
        json!({
            "workspace_id": workspace.as_str(),
            "fleet_id": fleet.as_str(),
            "request_body": { "message": "hi" },
        }),
    )
    .await;
    assert_eq!(blocked_write.status(), StatusCode::OK);
    let rpc: Value = blocked_write.json().await.expect("JSON-RPC tool error");
    assert_eq!(rpc.pointer("/result/isError"), Some(&json!(true)), "{rpc}");
    let inner: Value = serde_json::from_str(
        rpc.pointer("/result/content/0/text")
            .and_then(Value::as_str)
            .expect("inner problem JSON"),
    )
    .expect("parsed inner problem");
    assert_eq!(
        inner.get("error_code").and_then(Value::as_str),
        Some("UZ-AUTH-022"),
        "{inner}"
    );

    // Same EdDSA MCP token is refused on the tenant REST plane.
    let on_rest = daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(read_token)
        .send()
        .await
        .expect("GET /v1/users/me");
    assert_eq!(on_rest.status(), StatusCode::UNAUTHORIZED);

    assert_disallowed_and_wrong_audience_resources_refused(
        &rauthy,
        &daemon,
        &created.id,
        secret,
        other_resource,
        workspace.as_str(),
    )
    .await;

    rauthy.delete_client(&created.id).await;
    daemon.shutdown().await;
}
