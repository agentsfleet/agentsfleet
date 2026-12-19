//! The sealed credentials a scenario seeds: the provider key the pull path
//! decrypts to dial, the tenant API key the tenant plane authenticates by, and
//! a key the activation ladder admits.
//!
//! Split from `e2e_seed.rs` by concern (RULE FLL): the rows there are the pull
//! path's preconditions and move when it starts consulting something new;
//! these move when the vault's envelope or the key tables do.
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use af_core::id::Uuid7;
use af_crypto::aad::Aad;
use af_crypto::envelope::Sealer;
use af_crypto::secret::Kek;
use agentsfleetd::serve::Booted;
use axum::Json;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use jiff::Timestamp;
use jiff_sqlx::ToSqlx as _;
use serde::Deserialize;
use serde_json::json;

use crate::e2e::{GOOD_KEK, PROVIDER};

#[path = "e2e_provider_key.rs"]
mod provider;
pub(crate) use provider::seed_provider_key;
use provider::{PROVIDER_KEY_KIND, provider_key_body, vault_row};

/// The key name a tenant-plane scenario authenticates under.
///
/// One name per tenant is enough: `uq_api_keys_tenant_id_name` is scoped
/// to the tenant, and every scenario mints its own tenant id.
const TENANT_KEY_NAME: &str = "e2e-tenant-plane";

/// In-process registry mapping fixture `ak_` secrets to their Clerk subject.
static REGISTERED_KEYS: LazyLock<Mutex<HashMap<String, String>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

/// Registers `token` as an active Clerk API key belonging to `subject`.
pub(crate) fn register_clerk_api_key(token: &str, subject: &str) {
    REGISTERED_KEYS
        .lock()
        .expect("api key registry lock")
        .insert(token.to_owned(), subject.to_owned());
}

#[derive(Deserialize)]
pub(crate) struct VerifyApiKeyRequest {
    secret: String,
}

/// Mock Clerk `POST /api_keys/verify` handler shared by E2E provider listeners.
pub(crate) fn verify_clerk_api_key(Json(body): Json<VerifyApiKeyRequest>) -> impl IntoResponse {
    let subject = REGISTERED_KEYS
        .lock()
        .expect("api key registry lock")
        .get(&body.secret)
        .cloned();
    subject.map_or_else(
        || {
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "errors": [{ "code": "api_key_not_found" }] })),
            )
                .into_response()
        },
        |sub| {
            (
                StatusCode::OK,
                Json(json!({
                    "id": format!("ak_e2e_{sub}"),
                    "name": TENANT_KEY_NAME,
                    "subject": sub,
                    "revoked": false,
                    "expired": false,
                    "created_at": 1_760_000_000_000_i64,
                })),
            )
                .into_response()
        },
    )
}

/// Mock Clerk `GET /api_keys/{id}` handler confirming live key status.
pub(crate) fn get_clerk_api_key(
    axum::extract::Path(id): axum::extract::Path<String>,
) -> impl IntoResponse {
    let sub = id.strip_prefix("ak_e2e_").and_then(|candidate| {
        let guard = REGISTERED_KEYS.lock().expect("api key registry lock");
        guard
            .values()
            .any(|v| v == candidate)
            .then(|| candidate.to_owned())
    });
    sub.map_or_else(
        || {
            (
                StatusCode::NOT_FOUND,
                Json(json!({ "errors": [{ "code": "api_key_not_found" }] })),
            )
                .into_response()
        },
        |subject| {
            (
                StatusCode::OK,
                Json(json!({
                    "id": id,
                    "name": TENANT_KEY_NAME,
                    "subject": subject,
                    "revoked": false,
                    "expired": false,
                    "created_at": 1_760_000_000_000_i64,
                })),
            )
                .into_response()
        },
    )
}

/// Seeds a user for `tenant` and registers `token` in the mock Clerk key store.
pub(crate) async fn seed_tenant_key(booted: &Booted, tenant: &Uuid7, token: &str, now: Timestamp) {
    let _presented =
        afd_auth::credential::Presented::new(token).expect("the fixture token is well formed");
    let mut connection = booted
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    let user_id = afd_db::test_util::mint_id();
    let subject = format!("e2e:{user_id}");
    let email = format!("e2e-{user_id}@fixture.test");
    afd_db::test_util::UserSeed::new(&user_id, tenant, &subject, &email)
        .at(now)
        .insert(&mut *connection)
        .await
        .expect("the tenant credential owner must seed");
    register_clerk_api_key(token, &subject);
}

/// Seals a credential the ACTIVATION ladder admits, under `name`: the same
/// body and projection [`seed_provider_key`] writes, under a name of the
/// caller's own.
pub(crate) async fn seed_activatable_key(booted: &Booted, workspace: &Uuid7, name: &str) {
    seal_named(booted, workspace, name, Some(PROVIDER_KEY_KIND)).await;
}

/// Seals the same body under `name` with NO projection, as a row written
/// before the vault recorded what it holds: the metadata gate refuses it
/// before any decrypt (`UZ-PROVIDER-003`).
pub(crate) async fn seed_unprojected_key(booted: &Booted, workspace: &Uuid7, name: &str) {
    seal_named(booted, workspace, name, None).await;
}

async fn seal_named(booted: &Booted, workspace: &Uuid7, name: &str, kind: Option<&str>) {
    let kek = Kek::from_hex(GOOD_KEK).expect("the lane key is well formed");
    let envelope = Sealer::new()
        .seal(
            &kek,
            &Aad::new(workspace.as_str(), name),
            provider_key_body().as_bytes(),
        )
        .expect("the walk credential seals");
    let projected = kind.map(|_kind| PROVIDER);
    let stored_kind = kind.unwrap_or("custom_secret");

    let mut connection = booted
        .database
        .acquire()
        .await
        .expect("a pooled connection");
    sqlx::query(
        "INSERT INTO vault.secrets
           (id, workspace_id, key_name, kek_version,
            dek_ciphertext, dek_nonce, dek_tag, secret_nonce, secret_ciphertext, secret_tag,
            created_at, updated_at,
            meta_kind, meta_provider, meta_has_key)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $11,
                 $12, $13, $14)",
    )
    .bind(vault_row())
    .bind(workspace)
    .bind(name)
    .bind(envelope.kek_version())
    .bind(envelope.wrapped_dek())
    .bind(envelope.dek_nonce().as_slice())
    .bind(envelope.dek_tag().as_slice())
    .bind(envelope.payload_nonce().as_slice())
    .bind(envelope.payload_ciphertext())
    .bind(envelope.payload_tag().as_slice())
    .bind(af_core::clock::now().to_sqlx())
    .bind(stored_kind)
    .bind(projected)
    .bind(kind.map(|_kind| true))
    .execute(&mut *connection)
    .await
    .expect("the walk credential seed must scene");
}
