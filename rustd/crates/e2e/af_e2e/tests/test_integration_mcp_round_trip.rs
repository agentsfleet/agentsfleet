//! An AI app talks to a fleet: the official client connects to a running daemon
//! over HTTP, finds the fleet, sends it a message, and reads the reply a runner
//! gave.
//!
//! Named `test_integration_*` like the rest of the live-service suite; run by
//! `make test-integration`.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;

use af_core::id::Uuid7;
use af_crypto::signature::testing::Rs256Signer;
use afd_db::test_util::{UserSeed, mint_id};
use agentsfleetd::supervisor::Supervisor;
use axum::routing::get;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use rmcp::model::CallToolRequestParams;
use rmcp::service::RunningService;
use rmcp::transport::StreamableHttpClientTransport;
use rmcp::transport::streamable_http_client::StreamableHttpClientTransportConfig;
use rmcp::{RoleClient, ServiceExt as _};
use serde_json::{Value, json};

use crate::e2e::{Scenario, scenario_with};
use crate::test_integration_e2e_packed_cas::seed::settle_initial_turn;
use crate::wire::{capable_beat, heartbeat, report, report_body, wait_for_assignment};

const MCP_HOST: &str = "mcp.fixture.test";
const RESOURCE: &str = "https://mcp.fixture.test/mcp";
const KEY_ID: &str = "mcp-round-trip";

/// A token issuer that also answers the user API, for a person who may read
/// and message fleets.
struct Issuer {
    address: String,
    signer: Arc<Rs256Signer>,
}

impl Issuer {
    async fn start() -> Self {
        let signer = Arc::new(Rs256Signer::generate());
        let (modulus, exponent) = signer.public_components();
        let keys = json!({ "keys": [{
            "kty": "RSA", "kid": KEY_ID, "use": "sig", "alg": "RS256",
            "n": URL_SAFE_NO_PAD.encode(modulus),
            "e": URL_SAFE_NO_PAD.encode(exponent),
        }]});
        let person = json!({ "public_metadata": { "scopes": "fleet:read fleet:write" } });
        let app = axum::Router::new()
            .route(
                "/.well-known/jwks.json",
                get(async move || axum::Json(keys)),
            )
            .route("/users/{subject}", get(async move || axum::Json(person)));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("an ephemeral port binds");
        let address = listener.local_addr().expect("the bind has an address");
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self {
            address: format!("http://{address}"),
            signer,
        }
    }

    /// The token an app holds once `subject` let it in.
    fn token(&self, subject: &str) -> String {
        let part = |value: Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let header = part(json!({ "alg": "RS256", "typ": "JWT", "kid": KEY_ID }));
        let claims = part(json!({
            "iss": self.address,
            "sub": subject,
            "aud": RESOURCE,
            "scope": "fleet:read fleet:write",
            "exp": af_core::clock::now().as_second() + 300,
        }));
        let signed = format!("{header}.{claims}");
        let signature = URL_SAFE_NO_PAD.encode(self.signer.sign(signed.as_bytes()));
        format!("{signed}.{signature}")
    }
}

/// An app connected to `scene`'s daemon under the MCP server's own host name.
struct App(RunningService<RoleClient, ()>);

impl App {
    async fn connect(scene: &Scenario, token: String) -> Self {
        let address = scene.booted.address;
        #[expect(
            clippy::disallowed_methods,
            reason = "the client names the server by its public host, which only this test maps to the daemon it booted"
        )]
        let http = reqwest::Client::builder()
            .no_proxy()
            .resolve(MCP_HOST, address)
            .build()
            .expect("a client");
        let url = format!("http://{MCP_HOST}:{}/mcp", address.port());
        let config = StreamableHttpClientTransportConfig::with_uri(url).auth_header(token);
        let transport = StreamableHttpClientTransport::with_client(http, config);
        Self(().serve(transport).await.expect("the server initializes"))
    }

    /// Runs a tool that must succeed, and reads the body its route answered.
    async fn run(&self, tool: &'static str, arguments: &Value) -> Value {
        let arguments = arguments.as_object().expect("named arguments").clone();
        let request = CallToolRequestParams::new(tool).with_arguments(arguments);
        let result = self.0.call_tool(request).await.expect("the tool runs");
        let result = serde_json::to_value(result).expect("a result is JSON");
        assert_ne!(result.get("isError"), Some(&json!(true)), "{result}");
        result
            .pointer("/content/0/text")
            .and_then(Value::as_str)
            .and_then(|body| serde_json::from_str(body).ok())
            .expect("the route's body")
    }
}

/// The value of `field` on each row a page carries.
fn column<'page>(page: &'page Value, field: &str) -> Vec<&'page str> {
    let rows = page.get("items").and_then(Value::as_array);
    rows.expect("a page")
        .iter()
        .filter_map(|row| row.get(field).and_then(Value::as_str))
        .collect()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_mcp_client_sends_and_reads_a_reply() {
    let mut supervisor = Supervisor::new();
    let issuer = Issuer::start().await;
    let settings = [
        ("OIDC_ISSUER", issuer.address.as_str()),
        ("MCP_RESOURCE_URL", RESOURCE),
    ];
    let scene = scenario_with(&mut supervisor, Some(&issuer.address), &settings).await;
    settle_initial_turn(&scene).await;
    heartbeat(&scene, &capable_beat()).await;
    let subject = sign_up(&scene).await;
    let app = App::connect(&scene, issuer.token(&subject)).await;

    let offered = app.0.list_all_tools().await.expect("the tools list");
    assert_eq!(offered.len(), 5, "{offered:?}");
    let workspaces = app.run("list_tenant_workspaces", &json!({})).await;
    assert_eq!(column(&workspaces, "id"), [scene.workspace.as_str()]);
    let place = json!({ "workspace_id": scene.workspace.as_str() });
    let fleets = app.run("list_fleets", &place).await;
    assert_eq!(column(&fleets, "id"), [scene.fleet.as_str()]);

    let message = json!({
        "workspace_id": scene.workspace.as_str(),
        "fleet_id": scene.fleet.as_str(),
        "request_body": { "message": "what is the build doing?" },
    });
    let sent = app.run("post_fleet_message", &message).await;
    let turn = sent.get("turn_id").and_then(Value::as_str).expect("a turn");
    let turn = Uuid7::parse(turn).expect("a turn identifier");

    let (run, fence) = wait_for_assignment(&scene, &turn).await;
    let reply = report_body(&run, &turn, fence);
    report(&scene, &reply).await.expect("the reply is recorded");

    let read = json!({
        "workspace_id": scene.workspace.as_str(),
        "fleet_id": scene.fleet.as_str(),
        "turn_id": turn.as_str(),
    });
    let answered = app.run("get_fleet_turn", &read).await;
    assert_eq!(
        answered.get("response_text"),
        reply.get("response_text"),
        "the app reads what the runner answered: {answered}"
    );
    supervisor.shutdown().await;
    scene.cleanup().await;
}

/// A person in the scenario's account, by the subject their tokens name.
async fn sign_up(scene: &Scenario) -> String {
    let user = mint_id();
    let subject = format!("user_mcp_{user}");
    let email = format!("{subject}@fixture.test");
    let mut connection = scene.booted.database.acquire().await.expect("a connection");
    UserSeed::new(&user, &scene.tenant, &subject, &email)
        .insert(&mut *connection)
        .await
        .expect("the person signs up");
    subject
}
