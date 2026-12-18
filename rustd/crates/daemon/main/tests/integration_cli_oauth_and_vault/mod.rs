//! CLI OAuth 2.0 discovery, pure OIDC `id_token` auth, Clerk API-key lifecycle, and admin vault:
//! - `GET /v1/auth/cli-config` serves `{ issuer, client_id, app_url }` from `agentsfleetd.toml`
//!   with zero DB queries and zero `OIDC_ISSUER` env var (failing closed with 503 if unconfigured).
//! - Pure OIDC CLI `id_token` (`aud == client_id`) authenticates directly on `/v1/users/me` and
//!   `/v1/api-keys`, enforcing live Clerk scopes and refusing wrong audience / multi-`aud` without
//!   `azp` / expired (`UZ-AUTH-003`) / deleted / unprovisioned users.
//! - Retired `POST /v1/cli-credentials` returns 404.
//! - Clerk-backed `ak_` API keys complete create -> cached verify -> list -> revoke (immediate
//!   cache eviction -> 401 `UZ-APIKEY-004`) -> delete through the live daemon.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration proofs fail loudly on unmet preconditions"
)]

mod config;
mod mock_clerk;
mod sign_in;
mod sign_in_revoke;
mod vault;

use af_core::env::MapEnv;
use afd_db::config::DbRole;
use afd_db::test_util::{TenantSeed, TestDatabase, UserSeed, mint_id};
use agentsfleetd::serve::boot;
use agentsfleetd::supervisor::Supervisor;
use agentsfleetd::test_util::install_subscriber;
use axum::http::StatusCode;
use serde_json::{Value, json};

pub(crate) const GOOD_KEK: &str =
    "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
pub(crate) const AUDIENCE: &str = "https://api.oauth-fixture.test";
pub(crate) const CLIENT_ID: &str = "pub_cli_client_fixture";
pub(crate) const LIVE_SUBJECT: &str = "user_live_oauth_scopes";
pub(crate) const SIGN_IN_SUBJECT: &str = "user_live_sign_in_secrets";
pub(crate) const DELETED_SUBJECT: &str = "user_deleted_in_clerk";
pub(crate) const UNPROVISIONED_SUBJECT: &str = "user_not_in_agentsfleet_db";

pub(crate) fn direct_client() -> reqwest::Client {
    afd_identity::direct(std::time::Duration::from_secs(10))
        .build()
        .expect("http client")
}

pub(crate) fn toml_env<'a>(toml_path: &'a str, api_url: &'a str, nats: &'a str) -> MapEnv {
    let pairs: Vec<_> = [
        ("AGENTSFLEET_CONFIG_FILE", toml_path),
        ("DATABASE_URL_API", api_url),
        ("NATS_URL", nats),
        ("ENCRYPTION_MASTER_KEY", GOOD_KEK),
        ("CLERK_SECRET_KEY", "fixture-clerk-secret"),
    ]
    .into_iter()
    .chain(agentsfleetd::test_util::runner_stream::environment())
    .collect();
    MapEnv::from_pairs(pairs)
}

async fn get_me(client: &reqwest::Client, base: &str, token: &str) -> reqwest::Response {
    client
        .get(format!("{base}/v1/users/me"))
        .bearer_auth(token)
        .send()
        .await
        .expect("GET /v1/users/me")
}

async fn assert_oauth_rejections(client: &reqwest::Client, base: &str, provider_base: &str) {
    let future_exp = af_core::clock::now().as_second() + 300;
    let past_exp = af_core::clock::now().as_second() - 60;

    // Retired exchange endpoint is unmounted.
    let valid_cli = mock_clerk::sign_jwt(&json!({
        "iss": provider_base, "aud": CLIENT_ID, "sub": LIVE_SUBJECT, "exp": future_exp,
    }));
    let retired = client
        .post(format!("{base}/v1/cli-credentials"))
        .bearer_auth(&valid_cli)
        .json(&json!({ "machine_name": "macbook-pro" }))
        .send()
        .await
        .expect("POST /v1/cli-credentials");
    assert_eq!(retired.status(), StatusCode::NOT_FOUND);

    for (claims, expected) in [
        (
            json!({"iss": provider_base, "aud": "wrong_client_id", "sub": LIVE_SUBJECT, "exp": future_exp}),
            StatusCode::UNAUTHORIZED,
        ),
        (
            json!({"iss": provider_base, "aud": [CLIENT_ID, "other_aud"], "sub": LIVE_SUBJECT, "exp": future_exp}),
            StatusCode::UNAUTHORIZED,
        ),
        (
            json!({"iss": provider_base, "aud": CLIENT_ID, "sub": UNPROVISIONED_SUBJECT, "exp": future_exp}),
            StatusCode::UNAUTHORIZED,
        ),
    ] {
        let token = mock_clerk::sign_jwt(&claims);
        assert_eq!(get_me(client, base, &token).await.status(), expected);
    }

    // Deleted Clerk user resolves to zero live scopes, so scoped routes refuse with 403.
    let deleted_token = mock_clerk::sign_jwt(&json!({
        "iss": provider_base, "aud": CLIENT_ID, "sub": DELETED_SUBJECT, "exp": future_exp,
    }));
    let deleted_resp = client
        .get(format!("{base}/v1/api-keys"))
        .bearer_auth(&deleted_token)
        .send()
        .await
        .expect("GET /v1/api-keys for deleted user");
    assert_eq!(deleted_resp.status(), StatusCode::FORBIDDEN);

    let expired = mock_clerk::sign_jwt(&json!({
        "iss": provider_base, "aud": CLIENT_ID, "sub": LIVE_SUBJECT, "exp": past_exp,
    }));
    let expired_resp = get_me(client, base, &expired).await;
    assert_eq!(expired_resp.status(), StatusCode::UNAUTHORIZED);
    let body: Value = expired_resp.json().await.expect("expired json");
    assert_eq!(
        body.get("error_code").and_then(Value::as_str),
        Some("UZ-AUTH-003")
    );
}

async fn seed_oauth_users(owner: &afd_db::Db) {
    let (tenant_id, deleted_tenant_id, live_user_id, deleted_user_id) =
        (mint_id(), mint_id(), mint_id(), mint_id());
    let mut conn = owner.acquire().await.expect("owner conn");
    TenantSeed::new(&tenant_id)
        .insert(&mut *conn)
        .await
        .expect("tenant");
    TenantSeed::new(&deleted_tenant_id)
        .insert(&mut *conn)
        .await
        .expect("deleted tenant");
    UserSeed::new(&live_user_id, &tenant_id, LIVE_SUBJECT, "live@example.test")
        .insert(&mut *conn)
        .await
        .expect("seed live user");
    UserSeed::new(
        &deleted_user_id,
        &deleted_tenant_id,
        DELETED_SUBJECT,
        "deleted@example.test",
    )
    .insert(&mut *conn)
    .await
    .expect("seed deleted user");
}

async fn assert_pure_oidc_cli_and_clerk_api_keys(
    client: &reqwest::Client,
    base: &str,
    provider_base: &str,
    clerk: &mock_clerk::MockClerkState,
) {
    let exp = af_core::clock::now().as_second() + 300;
    let cli_token = mock_clerk::sign_jwt(&json!({
        "iss": provider_base,
        "aud": [CLIENT_ID, "extra_aud"],
        "azp": CLIENT_ID,
        "sub": LIVE_SUBJECT,
        "exp": exp,
    }));

    // 1. Pure OIDC CLI token authenticates directly and enforces live Clerk scopes.
    let me = get_me(client, base, &cli_token).await;
    assert_eq!(me.status(), StatusCode::OK);
    let me_body: Value = me.json().await.expect("me json");
    assert_eq!(
        me_body.get("credential").and_then(Value::as_str),
        Some("session_token")
    );
    let forbidden = client
        .post(format!("{base}/v1/workspaces"))
        .bearer_auth(&cli_token)
        .json(&json!({ "name": "should-be-refused" }))
        .send()
        .await
        .expect("forbidden workspace:admin");
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

    // 2. Create a Clerk-backed `ak_` API key.
    let created = client
        .post(format!("{base}/v1/api-keys"))
        .bearer_auth(&cli_token)
        .json(&json!({ "key_name": "ci-deploy" }))
        .send()
        .await
        .expect("POST /v1/api-keys");
    assert_eq!(created.status(), StatusCode::CREATED);
    let created_body: Value = created.json().await.expect("created json");
    let key_id = created_body
        .get("id")
        .and_then(Value::as_str)
        .expect("key id")
        .to_owned();
    let raw_key = created_body
        .get("key")
        .and_then(Value::as_str)
        .expect("raw key")
        .to_owned();
    assert!(raw_key.starts_with("ak_"), "expected ak_ prefix: {raw_key}");

    // 3. Verify twice: second call hits the 60s moka cache (only 1 Clerk verify call).
    assert_eq!(
        get_me(client, base, &raw_key).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        get_me(client, base, &raw_key).await.status(),
        StatusCode::OK
    );
    assert_eq!(
        clerk.verify_calls(),
        1,
        "second ak_ request must hit moka cache"
    );

    // 4. List returns the Clerk key.
    let listed = client
        .get(format!("{base}/v1/api-keys"))
        .bearer_auth(&cli_token)
        .send()
        .await
        .expect("GET /v1/api-keys");
    assert_eq!(listed.status(), StatusCode::OK);
    let listed_body: Value = listed.json().await.expect("list json");
    assert_eq!(
        listed_body
            .get("items")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );

    // 5. Revoke immediately evicts the cached `ak_` key.
    let revoked = client
        .patch(format!("{base}/v1/api-keys/{key_id}"))
        .bearer_auth(&cli_token)
        .json(&json!({ "active": false }))
        .send()
        .await
        .expect("PATCH /v1/api-keys/{id}");
    assert_eq!(revoked.status(), StatusCode::OK);

    let after_revoke = get_me(client, base, &raw_key).await;
    assert_eq!(after_revoke.status(), StatusCode::UNAUTHORIZED);
    let revoke_err: Value = after_revoke.json().await.expect("revoked err json");
    assert_eq!(
        revoke_err.get("error_code").and_then(Value::as_str),
        Some("UZ-APIKEY-004")
    );
    assert_eq!(
        clerk.verify_calls(),
        2,
        "evicted key re-verifies against Clerk"
    );

    // 6. Delete removes the revoked key.
    let deleted = client
        .delete(format!("{base}/v1/api-keys/{key_id}"))
        .bearer_auth(&cli_token)
        .send()
        .await
        .expect("DELETE /v1/api-keys/{id}");
    assert_eq!(deleted.status(), StatusCode::NO_CONTENT);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_cli_oidc_and_clerk_api_keys_roundtrip() {
    install_subscriber();
    let (provider_base, clerk_state, provider_task) = mock_clerk::start().await;
    let lane = TestDatabase::create().await;
    let owner = lane.open(DbRole::Migrator, &[]).await;
    afd_db::migrate::Migrator::new()
        .run(&owner)
        .await
        .expect("migrate isolated db");
    seed_oauth_users(&owner).await;

    let api_url = lane.api_url();
    let nats = afd_bus::test_util::lane_url().expect("lane NATS URL");
    let clerk_api_base = format!("{provider_base}/v1");
    let pairs: Vec<_> = [
        ("DATABASE_URL_API", api_url.as_str()),
        ("NATS_URL", nats.as_str()),
        ("ENCRYPTION_MASTER_KEY", GOOD_KEK),
        ("OIDC_ISSUER", provider_base.as_str()),
        ("OIDC_AUDIENCE", AUDIENCE),
        ("OIDC_CLIENT_ID", CLIENT_ID),
        ("CLERK_API_BASE", clerk_api_base.as_str()),
        ("CLERK_SECRET_KEY", "fixture-clerk-secret"),
    ]
    .into_iter()
    .chain(agentsfleetd::test_util::runner_stream::environment())
    .collect();

    let mut supervisor = Supervisor::new();
    let booted = boot(&MapEnv::from_pairs(pairs), 0, &mut supervisor)
        .await
        .expect("daemon boots against mock OIDC provider");
    let client = direct_client();
    let base = format!("http://{}", booted.address);
    assert_oauth_rejections(&client, &base, &provider_base).await;
    assert_pure_oidc_cli_and_clerk_api_keys(&client, &base, &provider_base, &clerk_state).await;

    assert!(supervisor.shutdown().await.is_clean());
    provider_task.abort();
    drop(booted);
    owner.close().await;
    lane.cleanup().await;
}
