//! Dimensions 4.1, 4.2, and 4.5 (`M270_001`):
//! - `GET /v1/auth/cli-config` serves `{ issuer, client_id, app_url }` from `agentsfleetd.toml`
//!   with zero DB queries and zero `OIDC_ISSUER` env var (failing closed with 503 if unconfigured).
//! - `POST /v1/cli-credentials` verifies a real RS256 Clerk OAuth 2.0 `id_token` (`aud == client_id`),
//!   refuses wrong audience / expired / deleted Clerk users, never widens other routes, and mints an
//!   `afc_` credential enforcing the user's live Clerk scopes.
//! - `posthog-analytics` admin vault bag loads once post-database and degrades silently on absent or
//!   malformed bags without leaking secrets.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "integration proofs fail loudly on unmet preconditions"
)]

use std::sync::Arc;

use af_core::env::MapEnv;
use af_core::test_util::trace::Capture;
use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use af_crypto::signature::testing::Rs256Signer;
use afd_db::config::DbRole;
use afd_db::test_util::statements::{Window, counted_database};
use afd_db::test_util::{TenantSeed, TestDatabase, UserSeed, WorkspaceSeed, mint_id};
use afd_vault::{SecretBody, SecretName, Vault};
use agentsfleetd::serve::{POSTHOG_VAULT_BAG_NAME, boot, open_analytics};
use agentsfleetd::supervisor::Supervisor;
use agentsfleetd::test_util::install_subscriber;
use axum::extract::Path;
use axum::http::StatusCode;
use axum::response::IntoResponse as _;
use axum::routing::get;
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Value, json};

const GOOD_KEK: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const KID: &str = "cli-oauth-fixture-key";
const AUDIENCE: &str = "https://api.oauth-fixture.test";
const CLIENT_ID: &str = "pub_cli_client_fixture";
const LIVE_SUBJECT: &str = "user_live_oauth_scopes";
const DELETED_SUBJECT: &str = "user_deleted_in_clerk";

/// Throwaway 2048-bit RSA key as PKCS#1 DER (never used outside unit/integration tests).
const TEST_KEY_PKCS1_B64: &str = "MIIEowIBAAKCAQEAxBs4iJWrDhpuy4GQyfrQhtnrXhzEM86cswmwrs9ouW5S4cCi+yzb+xsMZrK2n1AkVkep6c56My6P/13awSMYdtejrSs/b71W+iE83XSWPJJI4sjzUJ0UEU/AQMiMW6LVmWU55n25NyhVOrLxqO3DI5Kb6qlCxDL1yXgyKEmls1e0qXQD2kigsJp6QhcxXgPhAX6wUL0nhSUACPFG468iRU3DLR66dAsTcy7FjNWxh8ljC8ScM9Rm6yNo9i9CGTQQIRwAolMpIMcSxpBKEIhZpwkiEgtwkSvI1s+u5GxSZ6IyBM9tooyb1TlRsWhYm9pkrroGeG0Y3YSdZawXOWrEUwIDAQABAoIBAFC5J8dJXJU8mjjZB6GsxeOMlo8x5i2xMd2c8oayx9f0qtdUtYIREChIFQ29KOFhWuPNMgsVPEYPN6UVnDN+X9ajozNoJv+2/7OMtQIvuJwMV0ZLE6UuU5Fgs7G3G9eoqqYu/et7+x7SUmsMN9+ip33gHqA0tlAO7g/Vk0f0MOomSYGg85ClU9tUVqWS9WOZk7dDcF0zmXDG2aoZEE0oSV62ysQqtkX6ClC2XX4ZtiaBrPGEMB5yxNr6uPiHj7p0IAJtpxRa7jJ5ylWMYqqYGVsGBRkxYsFIDfXs79oxrs9Jf93wZ7A/yyhgWgU9B05LiO8jZ29VlMyu2BqgvP6ITzECgYEA+0UWu8O9vKEMOq2w8AZh9rDQL/L/mJNVFwKok6j6uBQgdvgN5M/ga8tfXj+PR8slFBhydDj80lESxNWwgTzcn7bNglSxdV4A+gCa01o5W6XE0mSe/hug+7pIR2wO9UYNT0gh10Av0xyUn62dLq2qBT60D0HzX57x5Axv6+Ua3TkCgYEAx8xKLWD18oavkQKucVXR/vTb8OWX6qrKG6IFEtzxOAyaRXN7y/cB7rJdl91ytTvZ4djc3lz+Zj9n3DU3HTtj85MktyomawKNpSif4BMx1MzS7cMX24y8ixBzHhroCObu4h200AIWEs3/4HhafTBVLj8tY65WiPfvqrYQPuKAOesCgYEAh3K2zoC1xvkJnpgCyWCnblPh5fcX0Seatsy4EuEERjaTSY5t7uogD/uRbTzV/92CH1MOX5hYsQcDFxgaDZDBXVctcRQ2lQ4XeKzayRPZ142Ei+Wxz0kVfpzsWZPmfFFG23YGyAHRxfuiInF0SbVT8X/bkF38047a1hPeQUs/MAECgYBQLQebPCyWHTw4ycWsz06MrD/SZJ/Y2J5wBk1Y63aVEmGZ+ySzjbSlz8fFGGVemtztR3Qie1jPOSR5dpVeUqXiaaqzIeP2zzh+DVZSugEmLud55+8b+Fb0yy4W558za1BzRo53Zk7rTuUec82ELTARdeLF/IDXR/9SFutgAM6J7wKBgF/WfKsWeV++aRYXS7vsJqq9xM+P1y9JNcIUtItVA7eYe9vbm8/mQ5e1Qln45k1EgzzkcYBBVbuTF5d92xMAHLfdZUjRCDMc752b9B6i1pgPUnd8w1YDoYK7V/wVavOhXuNPc+btdItLFps0+eOa2NCmJ7G4ekqIAvrTRwmwKlJa";

fn signer() -> Rs256Signer {
    let der = STANDARD
        .decode(TEST_KEY_PKCS1_B64)
        .expect("fixture PKCS#1 base64");
    Rs256Signer::from_pkcs1_der(&der)
}

fn jwks_json() -> Value {
    let (modulus, exponent) = signer().public_components();
    json!({
        "keys": [{
            "kty": "RSA",
            "kid": KID,
            "use": "sig",
            "alg": "RS256",
            "n": URL_SAFE_NO_PAD.encode(&modulus),
            "e": URL_SAFE_NO_PAD.encode(&exponent),
        }]
    })
}

fn sign_jwt(claims: &Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(format!(r#"{{"alg":"RS256","typ":"JWT","kid":"{KID}"}}"#));
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
    let input = format!("{header}.{payload}");
    let sig = signer().sign(input.as_bytes());
    format!("{input}.{}", URL_SAFE_NO_PAD.encode(&sig))
}

fn direct_client() -> reqwest::Client {
    afd_identity::direct(std::time::Duration::from_secs(10))
        .build()
        .expect("http client")
}

async fn mock_identity_provider() -> (String, tokio::task::JoinHandle<()>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock OIDC provider");
    let base = format!("http://{}", listener.local_addr().expect("provider addr"));
    let router = Router::new()
        .route("/.well-known/jwks.json", get(async || Json(jwks_json())))
        .route(
            "/v1/users/{sub}",
            get(async |Path(sub): Path<String>| match sub.as_str() {
                LIVE_SUBJECT => (
                    StatusCode::OK,
                    Json(json!({
                        "id": LIVE_SUBJECT,
                        "public_metadata": {
                            "scopes": "apikey:read"
                        }
                    })),
                )
                    .into_response(),
                _ => StatusCode::NOT_FOUND.into_response(),
            }),
        );
    let handle = tokio::spawn(async move {
        axum::serve(listener, router)
            .await
            .expect("mock OIDC provider serves until aborted");
    });
    (base, handle)
}

fn toml_env<'a>(toml_path: &'a str, api_url: &'a str, nats: &'a str) -> MapEnv {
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

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_cli_config_serves_toml_identity_without_env() {
    install_subscriber();
    let (database, owner) = counted_database().await;
    let nats = afd_bus::test_util::lane_url().expect("lane NATS URL");
    let api_url = database.api_url();
    let dir = tempfile::tempdir().expect("tempdir");
    let toml_path = dir.path().join("agentsfleetd.toml");
    std::fs::write(
        &toml_path,
        format!(
            r#"
[server]
app_url = "https://app.toml-fixture.test"

[identity]
issuer = "https://clerk.toml-fixture.test"
audience = "{AUDIENCE}"
client_id = "{CLIENT_ID}"
clerk_api_base = "https://api.clerk.toml-fixture.test/v1"
"#
        ),
    )
    .expect("write toml");
    let toml_str = toml_path.to_string_lossy().into_owned();

    // Notice: NO `OIDC_ISSUER`, `OIDC_AUDIENCE`, `OIDC_CLIENT_ID`, or `CLERK_API_BASE` in env!
    let mut supervisor = Supervisor::new();
    let booted = boot(&toml_env(&toml_str, &api_url, &nats), 0, &mut supervisor)
        .await
        .expect("daemon boots with [identity] read purely from agentsfleetd.toml");
    tokio::time::sleep(std::time::Duration::from_millis(250)).await;

    let client = direct_client();
    let window = Window::open(&owner).await;
    let resp = client
        .get(format!("http://{}/v1/auth/cli-config", booted.address))
        .send()
        .await
        .expect("GET /v1/auth/cli-config");
    let ran = window.close().await;

    assert_eq!(resp.status(), StatusCode::OK);
    let body: Value = resp.json().await.expect("json body");
    assert_eq!(
        body,
        json!({
            "issuer": "https://clerk.toml-fixture.test",
            "client_id": CLIENT_ID,
            "app_url": "https://app.toml-fixture.test"
        })
    );
    assert_eq!(
        ran.total(),
        0,
        "GET /v1/auth/cli-config must execute 0 DB statements, ran: {:?}",
        ran.statements()
    );
    assert!(supervisor.shutdown().await.is_clean());
    drop(booted);

    // Fail closed (503) when `[identity] client_id` is omitted.
    let no_client_toml = dir.path().join("no-client.toml");
    std::fs::write(
        &no_client_toml,
        format!(
            "[identity]\nissuer = \"https://clerk.toml-fixture.test\"\naudience = \"{AUDIENCE}\"\nclerk_api_base = \"https://api.clerk.toml-fixture.test/v1\"\n"
        ),
    )
    .expect("write no-client toml");
    let no_client_str = no_client_toml.to_string_lossy().into_owned();
    let mut supervisor2 = Supervisor::new();
    let booted2 = boot(
        &toml_env(&no_client_str, &api_url, &nats),
        0,
        &mut supervisor2,
    )
    .await
    .expect("daemon boots without client_id");
    let resp2 = client
        .get(format!("http://{}/v1/auth/cli-config", booted2.address))
        .send()
        .await
        .expect("GET /v1/auth/cli-config unconfigured");
    assert_eq!(resp2.status(), StatusCode::SERVICE_UNAVAILABLE);

    assert!(supervisor2.shutdown().await.is_clean());
    drop(booted2);
    owner.close().await;
    database.cleanup().await;
}

async fn post_cli_credential(
    client: &reqwest::Client,
    base: &str,
    token: &str,
) -> reqwest::Response {
    client
        .post(format!("{base}/v1/cli-credentials"))
        .bearer_auth(token)
        .json(&json!({ "machine_name": "macbook-pro" }))
        .send()
        .await
        .expect("POST /v1/cli-credentials")
}

async fn assert_oauth_rejections(client: &reqwest::Client, base: &str, provider_base: &str) {
    let future_exp = af_core::clock::now().as_second() + 300;
    let past_exp = af_core::clock::now().as_second() - 60;
    let valid_oauth = sign_jwt(&json!({
        "iss": provider_base, "aud": CLIENT_ID, "sub": LIVE_SUBJECT, "exp": future_exp,
    }));
    let wrong_aud = sign_jwt(&json!({
        "iss": provider_base, "aud": "wrong_client_id", "sub": LIVE_SUBJECT, "exp": future_exp,
    }));
    let expired_oauth = sign_jwt(&json!({
        "iss": provider_base, "aud": CLIENT_ID, "sub": LIVE_SUBJECT, "exp": past_exp,
    }));
    let deleted_oauth = sign_jwt(&json!({
        "iss": provider_base, "aud": CLIENT_ID, "sub": DELETED_SUBJECT, "exp": future_exp,
    }));

    // 1. OAuth id_token MUST NOT work on any other route.
    let other = client
        .get(format!("{base}/v1/users/me"))
        .bearer_auth(&valid_oauth)
        .send()
        .await
        .expect("GET /v1/users/me");
    assert_eq!(other.status(), StatusCode::UNAUTHORIZED);

    // 2. Wrong audience refused with 401.
    assert_eq!(
        post_cli_credential(client, base, &wrong_aud).await.status(),
        StatusCode::UNAUTHORIZED
    );

    // 3. Expired OAuth id_token refused with 401 (`UZ-AUTH-003`).
    let expired_resp = post_cli_credential(client, base, &expired_oauth).await;
    assert_eq!(expired_resp.status(), StatusCode::UNAUTHORIZED);
    let expired_body: Value = expired_resp.json().await.expect("expired json");
    assert_eq!(
        expired_body.get("error_code").and_then(Value::as_str),
        Some("UZ-AUTH-003")
    );

    // 4. Deleted user in Clerk (404 scopes) refused with 403.
    assert_eq!(
        post_cli_credential(client, base, &deleted_oauth)
            .await
            .status(),
        StatusCode::FORBIDDEN
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn integration_cli_credentials_mints_from_oauth_id_token_and_enforces_scopes() {
    install_subscriber();
    let (provider_base, provider_task) = mock_identity_provider().await;
    let lane = TestDatabase::create().await;
    let owner = lane.open(DbRole::Migrator, &[]).await;
    afd_db::migrate::Migrator::new()
        .run(&owner)
        .await
        .expect("migrate isolated db");

    let (tenant_id, deleted_tenant_id, live_user_id, deleted_user_id) =
        (mint_id(), mint_id(), mint_id(), mint_id());
    let mut conn = owner.acquire().await.expect("owner conn");
    TenantSeed::new(&tenant_id)
        .insert(&mut *conn)
        .await
        .expect("seed tenant");
    TenantSeed::new(&deleted_tenant_id)
        .insert(&mut *conn)
        .await
        .expect("seed deleted tenant");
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
    drop(conn);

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

    // 5. Valid OAuth id_token mints a durable `afc_` credential.
    let valid_oauth = sign_jwt(&json!({
        "iss": provider_base,
        "aud": CLIENT_ID,
        "sub": LIVE_SUBJECT,
        "exp": af_core::clock::now().as_second() + 300,
    }));
    let mint_resp = post_cli_credential(&client, &base, &valid_oauth).await;
    assert_eq!(mint_resp.status(), StatusCode::CREATED);
    let minted: Value = mint_resp.json().await.expect("minted json");
    let afc = minted
        .get("credential")
        .and_then(Value::as_str)
        .expect("credential string");
    assert!(afc.starts_with("afc_"), "expected afc_ token, got {afc}");

    // 6. Minted `afc_` enforces ONLY the user's live Clerk scopes (`apikey:read` only).
    let allowed = client
        .get(format!("{base}/v1/api-keys"))
        .bearer_auth(afc)
        .send()
        .await
        .expect("allowed apikey:read");
    assert_eq!(allowed.status(), StatusCode::OK);

    let forbidden = client
        .post(format!("{base}/v1/workspaces"))
        .bearer_auth(afc)
        .json(&json!({ "name": "should-be-refused" }))
        .send()
        .await
        .expect("forbidden workspace:admin");
    assert_eq!(forbidden.status(), StatusCode::FORBIDDEN);

    // 7. Existing `afc_` CANNOT self-mint another `afc_` (still refused with 403).
    assert_eq!(
        post_cli_credential(&client, &base, afc).await.status(),
        StatusCode::FORBIDDEN
    );

    assert!(supervisor.shutdown().await.is_clean());
    provider_task.abort();
    drop(booted);
    owner.close().await;
    lane.cleanup().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn integration_posthog_analytics_loads_from_admin_vault() {
    install_subscriber();
    let lane = TestDatabase::create().await;
    let owner = lane.open(DbRole::Migrator, &[]).await;
    afd_db::migrate::Migrator::new()
        .run(&owner)
        .await
        .expect("migrate isolated db");
    let (tenant_id, admin_ws) = (mint_id(), mint_id());
    let mut conn = owner.acquire().await.expect("owner conn");
    TenantSeed::new(&tenant_id)
        .insert(&mut *conn)
        .await
        .expect("seed tenant");
    WorkspaceSeed::new(&admin_ws, &tenant_id)
        .insert(&mut *conn)
        .await
        .expect("seed admin workspace");
    drop(conn);

    let db = lane.open(DbRole::Api, &[]).await;
    let kek = Arc::new(Kek::from_hex(GOOD_KEK).expect("good kek"));
    let vault = Vault::new(db.clone(), kek, Entropy::new());
    let bag_name = SecretName::parse(POSTHOG_VAULT_BAG_NAME).expect("valid bag name");

    // 1. Absent bag degrades silently.
    let absent = open_analytics(&vault, Some(&admin_ws), None).await;
    assert!(!absent.is_reporting());

    // 2. Malformed bag degrades silently and emits `posthog_analytics_bag_unusable` without secret value.
    let bad_raw = serde_json::value::RawValue::from_string(
        r#"{"wrong_key":"super-secret-do-not-log"}"#.to_owned(),
    )
    .expect("raw json");
    let bad_body = SecretBody::parse(&bad_raw).expect("body");
    vault
        .create(&admin_ws, &bag_name, &bad_body, af_core::clock::now())
        .await
        .expect("store malformed bag");
    let capture = Capture::install();
    let malformed = open_analytics(&vault, Some(&admin_ws), None).await;
    assert!(!malformed.is_reporting());
    let warn = capture.only("posthog_analytics_bag_unusable");
    assert!(
        !format!("{warn:?}").contains("super-secret-do-not-log"),
        "warn log must never leak bag contents"
    );

    // 3. Valid bag enables reporting.
    let good_raw = serde_json::value::RawValue::from_string(
        r#"{"api_key":"phc_vault_fixture_key"}"#.to_owned(),
    )
    .expect("raw json");
    let good_body = SecretBody::parse(&good_raw).expect("good body");
    vault
        .replace(&admin_ws, &bag_name, &good_body)
        .await
        .expect("replace valid bag");
    let live = open_analytics(&vault, Some(&admin_ws), Some("https://events.fixture.test")).await;
    assert!(live.is_reporting());
    live.flush().await;

    db.close().await;
    owner.close().await;
    lane.cleanup().await;
}
