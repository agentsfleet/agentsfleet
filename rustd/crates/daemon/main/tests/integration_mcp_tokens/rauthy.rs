//! A second identity provider, and a real one: Rauthy, in the lane's containers.
//!
//! The daemon is only pointed at it. What a stand-in could get wrong comes from
//! the provider itself: an issuer with a path, a key set at an address of its
//! own holding keys of types we do not use, and an audience that is a list.

use std::time::Duration;

use af_core::env::{EnvSource as _, ProcessEnv};
use afd_db::config::DbRole;
use afd_db::test_util::TestDatabase;
use axum::http::StatusCode;
use serde_json::{Value, json};

use super::{RESOURCE, SERVED, fleets_in, list_fleets};
use crate::integration_cli_oauth_and_vault::direct_client;
use crate::integration_cli_oauth_and_vault::sign_in::Harness;

/// The client `docker-compose.yml` declares, which is also the person its
/// tokens name. The stand-in user API answers for it as for any signed-in one.
const CLIENT: &str = "user_live_sign_in_secrets_rauthy";

/// The most a container that is starting is waited for. It takes about one.
const READY_WITHIN: Duration = Duration::from_secs(30);

struct Rauthy {
    client: reqwest::Client,
    base: String,
    secret: String,
}

impl Rauthy {
    fn from_lane() -> Self {
        let read = |name: &str| {
            let value = ProcessEnv.get(name);
            value.expect("TEST_RAUTHY_URL and TEST_RAUTHY_SECRET, which make test-integration sets")
        };
        Self {
            client: direct_client(),
            base: read("TEST_RAUTHY_URL"),
            secret: read("TEST_RAUTHY_SECRET"),
        }
    }

    /// Its discovery document, once it is up.
    async fn discovery(&self) -> Value {
        let url = format!("{}/.well-known/openid-configuration", self.base);
        let answered = async {
            loop {
                if let Ok(response) = self.client.get(&url).send().await {
                    break response;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        };
        tokio::time::timeout(READY_WITHIN, answered)
            .await
            .expect("Rauthy starts")
            .json()
            .await
            .expect("a discovery document")
    }

    /// Lets the client ask for tokens for `resource`.
    async fn allow(&self, resource: &str) {
        let url = format!("{}/clients/{CLIENT}", self.base);
        let key = format!("API-Key lane${}", self.secret);
        let found = self.client.get(&url).header("authorization", &key);
        let mut client: Value = found
            .send()
            .await
            .expect("Rauthy answers")
            .json()
            .await
            .expect("the declared client");
        if let Some(settings) = client.as_object_mut() {
            settings.insert("allowed_resources".to_owned(), json!([resource]));
        }
        let saved = self
            .client
            .put(&url)
            .header("authorization", &key)
            .json(&client)
            .send()
            .await
            .expect("Rauthy answers");
        assert_eq!(saved.status(), StatusCode::OK, "the client is updated");
    }

    /// A token for the client itself, issued for `resource` when one is named.
    async fn token(&self, resource: Option<&str>) -> String {
        let mut form = vec![
            ("grant_type", "client_credentials"),
            ("client_id", CLIENT),
            ("client_secret", &self.secret),
        ];
        form.extend(resource.map(|resource| ("resource", resource)));
        let issued: Value = self
            .client
            .post(format!("{}/oidc/token", self.base))
            .form(&form)
            .send()
            .await
            .expect("Rauthy answers")
            .json()
            .await
            .expect("a token answer");
        let token = issued.get("access_token").and_then(Value::as_str);
        token.expect("an access token").to_owned()
    }
}

/// The client's name is fixed, so its person lives in a database of this test's
/// own.
async fn own_database() -> TestDatabase {
    let lane = TestDatabase::create().await;
    let owner = lane.open(DbRole::Migrator, &[]).await;
    afd_db::migrate::Migrator::new()
        .run(&owner)
        .await
        .expect("the database migrates");
    owner.close().await;
    lane
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_real_rauthy_token_is_admitted() {
    let rauthy = Rauthy::from_lane();
    let discovery = rauthy.discovery().await;
    let published = |name: &str| discovery.get(name).and_then(Value::as_str);
    let settings = [
        SERVED,
        ("OIDC_ISSUER", published("issuer").expect("an issuer")),
        ("OIDC_JWKS_URL", published("jwks_uri").expect("a key set")),
    ];
    rauthy.allow(RESOURCE).await;
    let daemon = Harness::start_as(own_database().await, CLIENT.to_owned(), &settings).await;

    let for_us = rauthy.token(Some(RESOURCE)).await;
    let listed = list_fleets(&daemon, Some(&for_us)).await;
    assert_eq!(listed.status(), StatusCode::OK);
    assert_eq!(fleets_in(listed).await, [daemon.fleet.as_str()]);

    let at_api = daemon
        .client
        .get(format!("{}/v1/users/me", daemon.base))
        .bearer_auth(&for_us)
        .send()
        .await
        .expect("the daemon answers");
    assert_eq!(at_api.status(), StatusCode::UNAUTHORIZED, "issued for /mcp");

    let for_nobody = rauthy.token(None).await;
    let refused = list_fleets(&daemon, Some(&for_nobody)).await;
    assert_eq!(
        refused.status(),
        StatusCode::UNAUTHORIZED,
        "names no server"
    );
    daemon.shutdown().await;
}
