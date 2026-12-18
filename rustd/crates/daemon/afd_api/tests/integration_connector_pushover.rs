//! Pushover subscription connector integration suite: connect start, return
//! validation, forgery rejection, unsubscribe precedence, disconnect, and
//! unconfigured platform-app refusals.

#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration preconditions should fail the test loudly"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use af_core::error_code;
use afd_auth::scope::{Scope, ScopeSet};
use afd_connector::Provider;
use axum::Router;
use axum::routing::post;
use http::{Method, StatusCode};
use reqwest::Url;
use serde_json::{Value, json};
use tokio::sync::Mutex;

use crate::harness::{Fleet, code_of, json_body, send};
use crate::integration_connector_callback::fixture::Fixture;

const SUBSCRIPTION_CODE: &str = "sub-fixture-code";
const APP_TOKEN: &str = "po-app-fixture-token";
const USER_KEY: &str = "uFixtureKey1234567890";

struct FakePushover {
    origin: String,
    calls: Arc<AtomicUsize>,
    seen: Arc<Mutex<Vec<Value>>>,
    handle: tokio::task::JoinHandle<()>,
}

impl FakePushover {
    async fn start(status: StatusCode, reply: Value) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind loopback");
        let origin = format!("http://{}", listener.local_addr().expect("addr"));
        let calls = Arc::new(AtomicUsize::new(0));
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (calls_ref, seen_ref) = (Arc::clone(&calls), Arc::clone(&seen));
        let router = Router::new().route(
            "/1/users/validate.json",
            post(move |axum::Json(payload): axum::Json<Value>| {
                let (calls_ref, seen_ref, reply) =
                    (Arc::clone(&calls_ref), Arc::clone(&seen_ref), reply.clone());
                async move {
                    calls_ref.fetch_add(1, Ordering::SeqCst);
                    seen_ref.lock().await.push(payload);
                    (status, axum::Json(reply))
                }
            }),
        );
        let handle = tokio::spawn(async move {
            let _served = axum::serve(listener, router).await;
        });
        Self {
            origin,
            calls,
            seen,
            handle,
        }
    }

    fn router(&self, fixture: &Fixture, subject: &str) -> Router {
        Fleet::live(
            fixture.database.clone(),
            subject,
            ScopeSet::from_scopes(&Scope::ALL),
        )
        .with_live_api_key(&fixture.token, &fixture.subject)
        .with_live_api_key(&fixture.bystander_token, &fixture.bystander)
        .with_owned_workspace(fixture.workspace.clone())
        .with_platform_admin(
            af_core::id::Uuid7::parse(fixture.admin_workspace()).expect("admin id"),
        )
        .with_live_connectors(
            fixture.database.clone(),
            fixture.bus.clone(),
            self.origin.clone(),
        )
        .router()
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }

    fn close(self) {
        self.handle.abort();
    }
}

async fn seed_pushover_app(fixture: &Fixture) {
    fixture
        .seal(
            &Provider::Pushover.app_key(),
            &json!({"token": APP_TOKEN, "subscription_code": SUBSCRIPTION_CODE}).to_string(),
        )
        .await;
}

async fn start_pushover_url(router: &Router, fixture: &Fixture) -> String {
    let path = format!(
        "/v1/workspaces/{}/connectors/pushover/connect",
        fixture.workspace.as_str()
    );
    let reply = send(router, Method::POST, &path, Some(&fixture.token), "").await;
    assert_eq!(reply.status(), StatusCode::OK);
    json_body(reply)
        .await
        .get("install_url")
        .and_then(Value::as_str)
        .expect("install_url")
        .to_owned()
}

fn state_from_subscribe_url(install_url: &str) -> String {
    let parsed = Url::parse(install_url).expect("subscribe URL");
    let success_raw = parsed
        .query_pairs()
        .find_map(|(k, v)| (k == "success").then(|| v.into_owned()))
        .expect("success query param");
    Url::parse(&success_raw)
        .expect("success URL")
        .query_pairs()
        .find_map(|(k, v)| (k == "state").then(|| v.into_owned()))
        .expect("state in success URL")
}

async fn catalogue_entry(router: &Router, fixture: &Fixture) -> Value {
    let path = format!("/v1/workspaces/{}/connectors", fixture.workspace.as_str());
    let reply = send(router, Method::GET, &path, Some(&fixture.token), "").await;
    assert_eq!(reply.status(), StatusCode::OK);
    json_body(reply)
        .await
        .as_array()
        .expect("catalogue array")
        .iter()
        .find(|row| row.get("id").and_then(Value::as_str) == Some("pushover"))
        .cloned()
        .expect("pushover catalogue entry")
}

#[tokio::test]
async fn integration_pushover_connect_answers_the_subscription_url() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    seed_pushover_app(&fixture).await;
    let vendor = FakePushover::start(StatusCode::OK, json!({"status": 1})).await;
    let router = vendor.router(&fixture, &fixture.subject);

    let parsed = Url::parse(&start_pushover_url(&router, &fixture).await).expect("subscribe URL");
    assert_eq!(parsed.host_str(), Some("pushover.net"));
    assert_eq!(parsed.path(), format!("/subscribe/{SUBSCRIPTION_CODE}"));
    let pairs: std::collections::BTreeMap<_, _> = parsed.query_pairs().into_owned().collect();
    let success = pairs.get("success").expect("success");
    let failure = pairs.get("failure").expect("failure");
    assert!(success.contains("/api/connectors/pushover/callback"));
    assert!(success.contains("state="));
    assert!(failure.contains("error=denied"));

    vendor.close();
    fixture.cleanup().await;
}

#[tokio::test]
async fn integration_pushover_return_stores_the_user_key() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    seed_pushover_app(&fixture).await;
    let vendor = FakePushover::start(StatusCode::OK, json!({"status": 1})).await;
    let router = vendor.router(&fixture, &fixture.subject);

    let state = state_from_subscribe_url(&start_pushover_url(&router, &fixture).await);
    let callback = format!("/v1/connectors/pushover/callback?state={state}");
    let body = json!({"pushover_user_key": USER_KEY}).to_string();
    let landed = send(
        &router,
        Method::POST,
        &callback,
        Some(&fixture.token),
        &body,
    )
    .await;
    assert_eq!(landed.status(), StatusCode::FOUND);
    assert_eq!(vendor.calls(), 1);
    assert_eq!(
        vendor.seen.lock().await.first(),
        Some(&json!({"token": APP_TOKEN, "user": USER_KEY}))
    );

    let grant = fixture
        .grant(Provider::Pushover)
        .await
        .expect("pushover handle stored");
    assert_eq!(
        grant.get("integration").and_then(Value::as_str),
        Some("pushover")
    );
    assert_eq!(
        grant.get("user_key").and_then(Value::as_str),
        Some(USER_KEY)
    );
    assert!(grant.get("token").is_none());
    assert!(
        grant
            .get("connected_at_ms")
            .and_then(Value::as_i64)
            .is_some()
    );

    let entry = catalogue_entry(&router, &fixture).await;
    assert_eq!(
        entry.get("archetype").and_then(Value::as_str),
        Some("subscription")
    );
    assert_eq!(entry.get("configured").and_then(Value::as_bool), Some(true));
    assert_eq!(entry.get("connected").and_then(Value::as_bool), Some(true));

    vendor.close();
    fixture.cleanup().await;
}

#[tokio::test]
async fn integration_pushover_return_refuses_invalid_user_key_from_vendor() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    seed_pushover_app(&fixture).await;
    let vendor = FakePushover::start(
        StatusCode::BAD_REQUEST,
        json!({"status": 0, "errors": ["user identifier is not valid"]}),
    )
    .await;
    let router = vendor.router(&fixture, &fixture.subject);

    let state = state_from_subscribe_url(&start_pushover_url(&router, &fixture).await);
    let callback = format!("/v1/connectors/pushover/callback?state={state}");
    let body = json!({"pushover_user_key": "uBadKey000"}).to_string();
    let refused = send(
        &router,
        Method::POST,
        &callback,
        Some(&fixture.token),
        &body,
    )
    .await;
    assert_eq!(refused.status(), StatusCode::BAD_GATEWAY);
    assert_eq!(
        code_of(refused).await,
        error_code::CONNECTOR_OAUTH_EXCHANGE_FAILED.as_str()
    );
    assert!(fixture.grant(Provider::Pushover).await.is_none());

    vendor.close();
    fixture.cleanup().await;
}

#[tokio::test]
async fn integration_pushover_return_refuses_a_forged_or_reused_state() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    seed_pushover_app(&fixture).await;
    let vendor = FakePushover::start(StatusCode::OK, json!({"status": 1})).await;
    let owner_router = vendor.router(&fixture, &fixture.subject);
    let bystander_router = vendor.router(&fixture, &fixture.bystander);
    let body = json!({"pushover_user_key": USER_KEY}).to_string();

    let no_state = send(
        &owner_router,
        Method::POST,
        "/v1/connectors/pushover/callback",
        Some(&fixture.token),
        &body,
    )
    .await;
    assert_eq!(no_state.status(), StatusCode::BAD_REQUEST);
    assert_eq!(
        code_of(no_state).await,
        error_code::INVALID_REQUEST.as_str()
    );

    let forged = send(
        &owner_router,
        Method::POST,
        "/v1/connectors/pushover/callback?state=forged.sig",
        Some(&fixture.token),
        &body,
    )
    .await;
    assert_eq!(
        code_of(forged).await,
        error_code::CONNECTOR_STATE_INVALID.as_str()
    );

    let state = state_from_subscribe_url(&start_pushover_url(&owner_router, &fixture).await);
    let callback = format!("/v1/connectors/pushover/callback?state={state}");
    let foreign = send(
        &bystander_router,
        Method::POST,
        &callback,
        Some(&fixture.bystander_token),
        &body,
    )
    .await;
    assert_eq!(
        code_of(foreign).await,
        error_code::CONNECTOR_STATE_INVALID.as_str()
    );
    assert_eq!(vendor.calls(), 0);
    assert!(fixture.grant(Provider::Pushover).await.is_none());

    let first = send(
        &owner_router,
        Method::POST,
        &callback,
        Some(&fixture.token),
        &body,
    )
    .await;
    assert_eq!(first.status(), StatusCode::FOUND);
    let replay = send(
        &owner_router,
        Method::POST,
        &callback,
        Some(&fixture.token),
        &body,
    )
    .await;
    assert_eq!(
        code_of(replay).await,
        error_code::CONNECTOR_STATE_INVALID.as_str()
    );
    assert_eq!(vendor.calls(), 1);

    vendor.close();
    fixture.cleanup().await;
}

#[tokio::test]
async fn integration_pushover_unsubscribe_and_disconnect_forget_the_connection() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    seed_pushover_app(&fixture).await;
    let vendor = FakePushover::start(StatusCode::OK, json!({"status": 1})).await;
    let router = vendor.router(&fixture, &fixture.subject);
    let body = json!({"pushover_user_key": USER_KEY}).to_string();

    let s1 = state_from_subscribe_url(&start_pushover_url(&router, &fixture).await);
    assert_eq!(
        send(
            &router,
            Method::POST,
            &format!("/v1/connectors/pushover/callback?state={s1}"),
            Some(&fixture.token),
            &body
        )
        .await
        .status(),
        StatusCode::FOUND
    );
    assert!(fixture.grant(Provider::Pushover).await.is_some());

    // Unsubscribe return with no user_key takes precedence and disconnects.
    let s2 = state_from_subscribe_url(&start_pushover_url(&router, &fixture).await);
    let unsub = send(
        &router,
        Method::POST,
        &format!("/v1/connectors/pushover/callback?state={s2}"),
        Some(&fixture.token),
        r#"{"pushover_unsubscribed":true}"#,
    )
    .await;
    assert_eq!(unsub.status(), StatusCode::FOUND);
    assert!(fixture.grant(Provider::Pushover).await.is_none());
    assert_eq!(
        catalogue_entry(&router, &fixture)
            .await
            .get("connected")
            .and_then(Value::as_bool),
        Some(false)
    );

    // Reconnect and remove via DELETE /connectors/pushover.
    let s3 = state_from_subscribe_url(&start_pushover_url(&router, &fixture).await);
    assert_eq!(
        send(
            &router,
            Method::POST,
            &format!("/v1/connectors/pushover/callback?state={s3}"),
            Some(&fixture.token),
            &body
        )
        .await
        .status(),
        StatusCode::FOUND
    );
    let disconnect_path = format!(
        "/v1/workspaces/{}/connectors/pushover",
        fixture.workspace.as_str()
    );
    assert_eq!(
        send(
            &router,
            Method::DELETE,
            &disconnect_path,
            Some(&fixture.token),
            ""
        )
        .await
        .status(),
        StatusCode::NO_CONTENT
    );
    assert!(fixture.grant(Provider::Pushover).await.is_none());

    vendor.close();
    fixture.cleanup().await;
}

#[tokio::test]
async fn integration_pushover_connect_needs_the_platform_app() {
    let fixture = Fixture::create().await;
    fixture.seed().await;
    let vendor = FakePushover::start(StatusCode::OK, json!({"status": 1})).await;
    let router = vendor.router(&fixture, &fixture.subject);
    let connect_path = format!(
        "/v1/workspaces/{}/connectors/pushover/connect",
        fixture.workspace.as_str()
    );

    assert_eq!(
        catalogue_entry(&router, &fixture)
            .await
            .get("configured")
            .and_then(Value::as_bool),
        Some(false)
    );
    let refused = send(
        &router,
        Method::POST,
        &connect_path,
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(
        code_of(refused).await,
        error_code::CONNECTOR_NOT_CONFIGURED.as_str()
    );

    // Incomplete app-pushover (missing subscription_code) -> still configured: false.
    fixture
        .seal(
            &Provider::Pushover.app_key(),
            &json!({"token": APP_TOKEN}).to_string(),
        )
        .await;
    assert_eq!(
        catalogue_entry(&router, &fixture)
            .await
            .get("configured")
            .and_then(Value::as_bool),
        Some(false)
    );
    let refused_incomplete = send(
        &router,
        Method::POST,
        &connect_path,
        Some(&fixture.token),
        "",
    )
    .await;
    assert_eq!(
        code_of(refused_incomplete).await,
        error_code::CONNECTOR_NOT_CONFIGURED.as_str()
    );

    vendor.close();
    fixture.cleanup().await;
}
