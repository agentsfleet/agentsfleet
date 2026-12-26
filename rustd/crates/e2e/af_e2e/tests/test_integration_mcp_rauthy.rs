//! An AI app talks to a fleet through real Rauthy `0.38.5` with zero hand-made
//! tokens: `401 WWW-Authenticate` → RFC 9728 protected-resource discovery →
//! Rauthy `OpenID` Connect discovery → real `EdDSA` access token → official `rmcp`
//! `list_all_tools` and `post_fleet_message` / `get_fleet_turn` round-trip.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::time::Duration;

use af_core::env::{EnvSource as _, ProcessEnv};
use af_core::id::Uuid7;
use afd_db::test_util::{UserSeed, mint_id};
use agentsfleetd::supervisor::Supervisor;
use axum::http::StatusCode;
use axum::http::header::{ACCEPT, HOST, WWW_AUTHENTICATE};
use rmcp::ServiceExt as _;
use rmcp::model::CallToolRequestParams;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use serde_json::{Value, json};

use crate::e2e::scenario_with;
use crate::test_integration_e2e_packed_cas::seed::settle_initial_turn;
use crate::wire::{capable_beat, heartbeat, report, report_body, wait_for_assignment};

const MCP_HOST: &str = "mcp.fixture.test";
const RESOURCE: &str = "https://mcp.fixture.test/mcp";
const READY_WITHIN: Duration = Duration::from_secs(30);

fn lane_rauthy() -> (String, String) {
    let base = ProcessEnv
        .get("TEST_RAUTHY_URL")
        .expect("TEST_RAUTHY_URL set by make test-integration");
    let secret = ProcessEnv
        .get("TEST_RAUTHY_SECRET")
        .expect("TEST_RAUTHY_SECRET set by make test-integration");
    (base, secret)
}

async fn wait_discovery(http: &reqwest::Client, base: &str) -> Value {
    let url = format!("{base}/.well-known/openid-configuration");
    let answered = async {
        loop {
            if let Ok(resp) = http.get(&url).send().await
                && resp.status().is_success()
            {
                break resp;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    };
    tokio::time::timeout(READY_WITHIN, answered)
        .await
        .expect("Rauthy discovery responds")
        .json()
        .await
        .expect("discovery JSON")
}

async fn create_eddsa_mcp_client(
    http: &reqwest::Client,
    rauthy_base: &str,
    api_key: &str,
) -> (String, String) {
    let client_id = format!("af_rmcp_{}", mint_id().as_str().replace('-', ""));
    let created: Value = http
        .post(format!("{rauthy_base}/clients"))
        .header("authorization", api_key)
        .json(&json!({
            "id": client_id,
            "name": client_id,
            "confidential": true,
            "redirect_uris": ["http://127.0.0.1/cb"],
        }))
        .send()
        .await
        .expect("POST /clients")
        .json()
        .await
        .expect("created client JSON");
    let mut updated = created;
    if let Some(obj) = updated.as_object_mut() {
        obj.insert("enabled".to_owned(), json!(true));
        obj.insert("confidential".to_owned(), json!(true));
        obj.insert("flows_enabled".to_owned(), json!(["client_credentials"]));
        obj.insert("access_token_alg".to_owned(), json!("EdDSA"));
        obj.insert("id_token_alg".to_owned(), json!("EdDSA"));
        obj.insert("scopes".to_owned(), json!(["fleet:read", "fleet:write"]));
        obj.insert(
            "default_scopes".to_owned(),
            json!(["fleet:read", "fleet:write"]),
        );
        obj.insert("allowed_resources".to_owned(), json!([RESOURCE]));
        obj.insert("access_token_lifetime".to_owned(), json!(60));
    }
    let put = http
        .put(format!("{rauthy_base}/clients/{client_id}"))
        .header("authorization", api_key)
        .json(&updated)
        .send()
        .await
        .expect("PUT client");
    assert_eq!(put.status(), StatusCode::OK);

    let secret_json: Value = http
        .post(format!("{rauthy_base}/clients/{client_id}/secret"))
        .header("authorization", api_key)
        .send()
        .await
        .expect("POST client secret")
        .json()
        .await
        .expect("secret JSON");
    let secret = secret_json
        .get("secret")
        .and_then(Value::as_str)
        .expect("secret")
        .to_owned();
    (client_id, secret)
}

fn extract_resource_metadata_path(challenge: &str) -> String {
    let (_, after) = challenge
        .split_once("resource_metadata=\"")
        .expect("resource_metadata parameter");
    let (full, _) = after.split_once('"').expect("closing quote");
    let parsed = reqwest::Url::parse(full).expect("resource_metadata URL");
    parsed.path().to_owned()
}

async fn discover_and_mint_eddsa_token(
    direct: &reqwest::Client,
    daemon_base: &str,
    client_id: &str,
    client_secret: &str,
) -> String {
    // 1. Unauthenticated MCP call yields 401 + WWW-Authenticate pointing at RFC 9728 metadata.
    let unauth = direct
        .post(format!("{daemon_base}/mcp"))
        .header(HOST, MCP_HOST)
        .header(ACCEPT, "application/json, text/event-stream")
        .json(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))
        .send()
        .await
        .expect("unauthenticated /mcp");
    assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);
    let challenge = unauth
        .headers()
        .get(WWW_AUTHENTICATE)
        .and_then(|v| v.to_str().ok())
        .expect("WWW-Authenticate header");
    let metadata_path = extract_resource_metadata_path(challenge);

    // 2. Fetch RFC 9728 protected-resource metadata to discover Rauthy's issuer.
    let prm: Value = direct
        .get(format!("{daemon_base}{metadata_path}"))
        .header(HOST, MCP_HOST)
        .send()
        .await
        .expect("protected-resource metadata")
        .json()
        .await
        .expect("PRM JSON");
    assert_eq!(prm.get("resource").and_then(Value::as_str), Some(RESOURCE));
    let auth_server = prm
        .pointer("/authorization_servers/0")
        .and_then(Value::as_str)
        .expect("authorization_server");
    let oidc_doc = wait_discovery(direct, auth_server.trim_end_matches('/')).await;
    let token_endpoint = oidc_doc
        .get("token_endpoint")
        .and_then(Value::as_str)
        .expect("token_endpoint");

    // 3. Exchange credentials directly with Rauthy's discovered token_endpoint (zero hand-made JWTs).
    let token_resp: Value = direct
        .post(token_endpoint)
        .form(&[
            ("grant_type", "client_credentials"),
            ("client_id", client_id),
            ("client_secret", client_secret),
            ("scope", "fleet:read fleet:write"),
            ("resource", RESOURCE),
        ])
        .send()
        .await
        .expect("Rauthy token")
        .json()
        .await
        .expect("token JSON");
    token_resp
        .get("access_token")
        .and_then(Value::as_str)
        .expect("real Rauthy EdDSA access_token")
        .to_owned()
}

async fn connect_rmcp(
    address: std::net::SocketAddr,
    access_token: String,
) -> rmcp::service::RunningService<rmcp::RoleClient, ()> {
    #[expect(
        clippy::disallowed_methods,
        reason = "maps MCP_HOST to the ephemeral daemon address for rmcp"
    )]
    let mcp_http = reqwest::Client::builder()
        .no_proxy()
        .resolve(MCP_HOST, address)
        .build()
        .expect("rmcp client");
    let mcp_url = format!("http://{MCP_HOST}:{}/mcp", address.port());
    let config = StreamableHttpClientTransportConfig::with_uri(mcp_url).auth_header(access_token);
    ().serve(StreamableHttpClientTransport::with_client(mcp_http, config))
        .await
        .expect("rmcp initializes against real Rauthy")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_rmcp_client_discovers_real_rauthy_and_completes_a_tool_round_trip() {
    let (rauthy_base, rauthy_secret) = lane_rauthy();
    let api_key = format!("API-Key lane${rauthy_secret}");
    #[expect(
        clippy::disallowed_methods,
        reason = "test client dials local Rauthy container directly without proxy"
    )]
    let direct = reqwest::Client::builder()
        .no_proxy()
        .build()
        .expect("direct HTTP client");
    let rauthy_doc = wait_discovery(&direct, &rauthy_base).await;
    let rauthy_issuer = rauthy_doc
        .get("issuer")
        .and_then(Value::as_str)
        .expect("Rauthy issuer");

    let mut supervisor = Supervisor::new();
    let settings = [
        ("IDENTITY_PROVIDER", "rauthy"),
        ("OIDC_ISSUER", rauthy_issuer),
        ("MCP_RESOURCE_URL", RESOURCE),
    ];
    let scene = scenario_with(&mut supervisor, None, &settings).await;
    settle_initial_turn(&scene).await;
    heartbeat(&scene, &capable_beat()).await;

    let (client_id, client_secret) = create_eddsa_mcp_client(&direct, &rauthy_base, &api_key).await;
    let user_id = mint_id();
    let mut conn = scene.booted.database.acquire().await.expect("db conn");
    UserSeed::new(
        &user_id,
        &scene.tenant,
        &client_id,
        &format!("{client_id}@selfhost.test"),
    )
    .insert(&mut *conn)
    .await
    .expect("seed user for Rauthy subject");
    drop(conn);

    let access_token =
        discover_and_mint_eddsa_token(&direct, &scene.base, &client_id, &client_secret).await;
    let service = connect_rmcp(scene.booted.address, access_token).await;

    let tools = service.list_all_tools().await.expect("list_all_tools");
    assert_eq!(tools.len(), 5, "{tools:?}");

    let call = |tool: &'static str, args: Value| {
        let req = CallToolRequestParams::new(tool)
            .with_arguments(args.as_object().expect("args object").clone());
        let service = &service;
        async move {
            let out = service.call_tool(req).await.expect("call_tool");
            let json = serde_json::to_value(out).expect("JSON tool result");
            assert_ne!(json.get("isError"), Some(&json!(true)), "{json}");
            json.pointer("/content/0/text")
                .and_then(Value::as_str)
                .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                .expect("tool JSON body")
        }
    };

    let sent = call(
        "post_fleet_message",
        json!({
            "workspace_id": scene.workspace.as_str(),
            "fleet_id": scene.fleet.as_str(),
            "request_body": { "message": "rauthy rmcp round trip" },
        }),
    )
    .await;
    let turn = Uuid7::parse(
        sent.get("turn_id")
            .and_then(Value::as_str)
            .expect("turn_id"),
    )
    .expect("turn uuid");
    let (run, fence) = wait_for_assignment(&scene, &turn).await;
    let reply = report_body(&run, &turn, fence);
    report(&scene, &reply).await.expect("runner reports reply");

    let answered = call(
        "get_fleet_turn",
        json!({
            "workspace_id": scene.workspace.as_str(),
            "fleet_id": scene.fleet.as_str(),
            "turn_id": turn.as_str(),
        }),
    )
    .await;
    assert_eq!(answered.get("response_text"), reply.get("response_text"));

    drop(
        direct
            .delete(format!("{rauthy_base}/clients/{client_id}"))
            .header("authorization", &api_key)
            .send()
            .await,
    );
    supervisor.shutdown().await;
    scene.cleanup().await;
}
