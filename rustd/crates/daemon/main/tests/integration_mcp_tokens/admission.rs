//! Every credential the daemon knows, on the plane it belongs to and off it.

use afd_auth::credential::Presented;
use afd_auth::directory::Digest;
use afd_db::test_util::{RunnerPolicy, RunnerSeed, TestDatabase, mint_id};
use axum::http::StatusCode;
use serde_json::{Value, json};

use super::{BOTH_SCOPES, RESOURCE, SERVED, list_fleets, token};
use crate::integration_cli_oauth_and_vault::sign_in::Harness;
use crate::integration_cli_oauth_and_vault::{AUDIENCE, CLIENT_ID, SIGN_IN_SUBJECT};

/// An enrolled runner's token.
async fn runner_token(daemon: &Harness) -> String {
    let id = mint_id();
    let token = format!("agt_r{}", id.as_str().replace('-', "").repeat(2));
    let presented =
        Presented::from_authorization(&format!("Bearer {token}")).expect("a bearer token");
    let digest = Digest::of(&presented);
    let policy = RunnerPolicy {
        sandbox_tier: "firecracker",
        network_policy: "deny_all_egress",
    };
    let mut connection = daemon
        .booted
        .database
        .acquire()
        .await
        .expect("a connection");
    RunnerSeed::new(&id, afd_state::sql::RUNNER_STATUS_ACTIVE, policy)
        .token_hash(digest.as_str())
        .insert(&mut *connection)
        .await
        .expect("a runner enrols");
    token
}

/// An account API key of the harness's person, minted at the provider.
async fn api_key(daemon: &Harness) -> String {
    let created: Value = daemon
        .client
        .post(format!("{}/v1/api_keys", daemon.provider))
        .json(&json!({ "subject": daemon.subject, "name": "ci" }))
        .send()
        .await
        .expect("the provider answers")
        .json()
        .await
        .expect("a key");
    let secret = created.get("secret").and_then(Value::as_str);
    secret.expect("a new key's secret").to_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn each_token_reaches_only_its_own_plane() {
    let subject = format!("{SIGN_IN_SUBJECT}_{}", mint_id());
    let daemon = Harness::start_as(TestDatabase::shared(), subject, &[SERVED]).await;
    let granted = json!({ "scope": BOTH_SCOPES });
    let session = json!({
        "metadata": { "tenant_id": daemon.tenant.as_str() },
        "scopes": BOTH_SCOPES,
    });
    let admitted = StatusCode::OK;
    let refused = StatusCode::UNAUTHORIZED;

    for (credential, bearer, at_mcp, at_api) in [
        (
            "an app's token",
            token(&daemon, &json!(RESOURCE), &granted),
            admitted,
            refused,
        ),
        (
            "a browser session",
            token(&daemon, &json!(AUDIENCE), &session),
            refused,
            admitted,
        ),
        (
            "a CLI identity token",
            token(&daemon, &json!(CLIENT_ID), &json!({})),
            refused,
            admitted,
        ),
        ("an API key", api_key(&daemon).await, refused, admitted),
        (
            "a runner's token",
            runner_token(&daemon).await,
            refused,
            refused,
        ),
        (
            "a token for both",
            token(&daemon, &json!([RESOURCE, AUDIENCE]), &granted),
            admitted,
            refused,
        ),
    ] {
        let mcp = list_fleets(&daemon, Some(&bearer)).await;
        let api = daemon
            .client
            .get(format!("{}/v1/users/me", daemon.base))
            .bearer_auth(&bearer)
            .send()
            .await
            .expect("the daemon answers");
        assert_eq!(mcp.status(), at_mcp, "{credential} at /mcp");
        assert_eq!(api.status(), at_api, "{credential} at /v1/users/me");
    }
    daemon.shutdown().await;
}
