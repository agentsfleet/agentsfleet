//! A person signs in from an AI app that Rauthy has never seen and nobody
//! approved, both ways an app can say who it is.

use std::time::Duration;

use af_core::id::Uuid7;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde_json::{Value, json};
use tokio::task::JoinHandle;

use super::browser::{AccessRequest, CALLBACK, random_text, redirect};
use super::client::{CreatedUser, Rauthy};
use super::daemon::{RauthyDaemon, jwt_header, own_database, seed_subject_fleet};
use super::self_hosted::call_mcp;
use crate::test_integration_mcp_tokens::{RESOURCE, SERVED, fleets_in};

/// The lane takes one registration a second, and tests may run at once.
const REGISTERED_WITHIN: Duration = Duration::from_secs(30);

/// How an app describes itself, whichever way it does so.
fn description() -> Value {
    json!({
        "client_name": "Unseen app",
        "redirect_uris": [CALLBACK],
        "grant_types": ["authorization_code", "refresh_token"],
        "token_endpoint_auth_method": "none",
    })
}

/// An app that publishes who it is at an address of its own, while this lives.
struct PublishedApp {
    client_id: String,
    server: JoinHandle<()>,
}

impl PublishedApp {
    async fn start() -> Self {
        // Every interface: on Linux the container arrives through Docker's
        // bridge address, which a loopback listener does not answer.
        let listener = tokio::net::TcpListener::bind("0.0.0.0:0")
            .await
            .expect("bind the app's site");
        let port = listener.local_addr().expect("the site's address").port();
        // A new path for each run: Rauthy keeps a document for one hour.
        let path = format!("/{}/app.json", random_text());
        let client_id = format!("http://host.docker.internal:{port}{path}");
        let mut document = description();
        if let Some(fields) = document.as_object_mut() {
            fields.insert("client_id".to_owned(), json!(client_id));
        }
        let site = Router::new()
            .route(&path, get(async |State(document)| Json::<Value>(document)))
            .with_state(document);
        let server = tokio::spawn(async move {
            axum::serve(listener, site)
                .await
                .expect("the app's site serves until aborted");
        });
        Self { client_id, server }
    }
}

impl Drop for PublishedApp {
    fn drop(&mut self) {
        self.server.abort();
    }
}

/// Registers an app with nobody's approval and answers its identifier.
async fn register(rauthy: &Rauthy) -> String {
    let discovery = rauthy.discovery().await;
    let endpoint = discovery
        .get("registration_endpoint")
        .and_then(Value::as_str)
        .expect("a registration endpoint");
    let registered = async {
        loop {
            let answer = rauthy
                .client
                .post(endpoint)
                .json(&description())
                .send()
                .await
                .expect("POST registration");
            if answer.status() != StatusCode::TOO_MANY_REQUESTS {
                break answer;
            }
            tokio::time::sleep(Duration::from_secs(1)).await;
        }
    };
    let answer = tokio::time::timeout(REGISTERED_WITHIN, registered)
        .await
        .expect("a turn to register");
    assert_eq!(answer.status(), StatusCode::CREATED);
    let app: Value = answer.json().await.expect("the registered app");
    app.get("client_id")
        .and_then(Value::as_str)
        .expect("client_id")
        .to_owned()
}

/// A person with one fleet, and a daemon that trusts the lane's Rauthy.
struct Scene {
    rauthy: Rauthy,
    person: CreatedUser,
    daemon: RauthyDaemon,
    workspace: Uuid7,
    fleet: Uuid7,
}

impl Scene {
    async fn open() -> Self {
        let rauthy = Rauthy::from_lane().await;
        let discovery = rauthy.discovery().await;
        let issuer = discovery
            .get("issuer")
            .and_then(Value::as_str)
            .expect("issuer");
        let person = rauthy.create_verified_user("unseen").await;
        let lane = own_database().await;
        let (_tenant, workspace, fleet) = seed_subject_fleet(&lane, &person.id).await;
        let daemon = RauthyDaemon::start(lane, &[SERVED, ("OIDC_ISSUER", issuer)], None).await;
        Self {
            rauthy,
            person,
            daemon,
            workspace,
            fleet,
        }
    }

    /// The app acts as the person on the MCP server, and nowhere else.
    async fn assert_reaches_only_mcp(&self, client_id: &str) {
        let tokens = AccessRequest::new(&self.rauthy, client_id, RESOURCE)
            .allowed_by(&self.person)
            .await;
        let token = tokens
            .get("access_token")
            .and_then(Value::as_str)
            .expect("access_token");
        let algorithm = jwt_header(token);
        assert_eq!(
            algorithm.get("alg").and_then(Value::as_str),
            Some("EdDSA"),
            "what Rauthy signs with when nobody chose"
        );

        let listed = call_mcp(
            &self.daemon,
            token,
            "list_fleets",
            json!({ "workspace_id": self.workspace.as_str() }),
        )
        .await;
        assert_eq!(listed.status(), StatusCode::OK);
        assert_eq!(fleets_in(listed).await, [self.fleet.as_str()]);

        let at_api = self
            .daemon
            .client
            .get(format!("{}/v1/users/me", self.daemon.base))
            .bearer_auth(token)
            .send()
            .await
            .expect("GET /v1/users/me");
        assert_eq!(at_api.status(), StatusCode::UNAUTHORIZED);
    }

    async fn close(self) {
        self.rauthy.delete_user(&self.person.id).await;
        self.daemon.shutdown().await;
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn rauthy_advertises_both_ways_in() {
    let discovery = Rauthy::from_lane().await.discovery().await;
    assert_eq!(
        discovery.get("client_id_metadata_document_supported"),
        Some(&json!(true))
    );
    assert!(
        discovery
            .get("registration_endpoint")
            .is_some_and(Value::is_string),
        "{discovery}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_with_a_published_identity_signs_in() {
    let scene = Scene::open().await;
    let app = PublishedApp::start().await;
    scene.assert_reaches_only_mcp(&app.client_id).await;
    scene.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_registers_itself_and_signs_in() {
    let scene = Scene::open().await;
    let app = register(&scene.rauthy).await;
    scene.assert_reaches_only_mcp(&app).await;
    scene.rauthy.delete_client(&app).await;
    scene.close().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_unseen_app_gets_no_code_without_consent() {
    let rauthy = Rauthy::from_lane().await;
    let person = rauthy.create_verified_user("unasked").await;
    let published = PublishedApp::start().await;
    let registered = register(&rauthy).await;
    for client_id in [&published.client_id, &registered] {
        AccessRequest::new(&rauthy, client_id, RESOURCE)
            .consent_asked(&person)
            .await;
    }
    rauthy.delete_client(&registered).await;
    rauthy.delete_user(&person.id).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_app_cannot_ask_for_another_address() {
    let rauthy = Rauthy::from_lane().await;
    let published = PublishedApp::start().await;
    let registered = register(&rauthy).await;
    for client_id in [&published.client_id, &registered] {
        let answer = AccessRequest::new(&rauthy, client_id, "https://elsewhere.fixture.test/mcp")
            .open()
            .await;
        assert_eq!(answer.status(), StatusCode::FOUND);
        let callback = redirect(&answer).expect("the app's callback");
        assert!(callback.as_str().starts_with(CALLBACK), "{callback}");
        let answered: Vec<_> = callback.query_pairs().collect();
        assert!(
            answered.contains(&("error".into(), "invalid_target".into())),
            "{callback}"
        );
        assert!(
            answered.iter().all(|(name, _)| name != "code"),
            "{callback}"
        );
    }
    rauthy.delete_client(&registered).await;
}
