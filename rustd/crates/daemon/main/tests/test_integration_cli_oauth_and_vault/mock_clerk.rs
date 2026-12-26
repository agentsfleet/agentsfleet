//! Mock Clerk OIDC + Backend API (`v1/users` + `v1/api_keys`) server for live daemon tests.
#![expect(
    clippy::expect_used,
    reason = "integration test server panics on invariant failure"
)]

use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use af_crypto::signature::testing::Rs256Signer;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::{Value, json};

use super::{LIVE_SUBJECT, SIGN_IN_SUBJECT, UNPROVISIONED_SUBJECT};

const KID: &str = "cli-oauth-fixture-key";

/// Throwaway 2048-bit RSA key as PKCS#1 DER (never used outside unit/integration tests).
const TEST_KEY_PKCS1_B64: &str = "MIIEowIBAAKCAQEAxBs4iJWrDhpuy4GQyfrQhtnrXhzEM86cswmwrs9ouW5S4cCi+yzb+xsMZrK2n1AkVkep6c56My6P/13awSMYdtejrSs/b71W+iE83XSWPJJI4sjzUJ0UEU/AQMiMW6LVmWU55n25NyhVOrLxqO3DI5Kb6qlCxDL1yXgyKEmls1e0qXQD2kigsJp6QhcxXgPhAX6wUL0nhSUACPFG468iRU3DLR66dAsTcy7FjNWxh8ljC8ScM9Rm6yNo9i9CGTQQIRwAolMpIMcSxpBKEIhZpwkiEgtwkSvI1s+u5GxSZ6IyBM9tooyb1TlRsWhYm9pkrroGeG0Y3YSdZawXOWrEUwIDAQABAoIBAFC5J8dJXJU8mjjZB6GsxeOMlo8x5i2xMd2c8oayx9f0qtdUtYIREChIFQ29KOFhWuPNMgsVPEYPN6UVnDN+X9ajozNoJv+2/7OMtQIvuJwMV0ZLE6UuU5Fgs7G3G9eoqqYu/et7+x7SUmsMN9+ip33gHqA0tlAO7g/Vk0f0MOomSYGg85ClU9tUVqWS9WOZk7dDcF0zmXDG2aoZEE0oSV62ysQqtkX6ClC2XX4ZtiaBrPGEMB5yxNr6uPiHj7p0IAJtpxRa7jJ5ylWMYqqYGVsGBRkxYsFIDfXs79oxrs9Jf93wZ7A/yyhgWgU9B05LiO8jZ29VlMyu2BqgvP6ITzECgYEA+0UWu8O9vKEMOq2w8AZh9rDQL/L/mJNVFwKok6j6uBQgdvgN5M/ga8tfXj+PR8slFBhydDj80lESxNWwgTzcn7bNglSxdV4A+gCa01o5W6XE0mSe/hug+7pIR2wO9UYNT0gh10Av0xyUn62dLq2qBT60D0HzX57x5Axv6+Ua3TkCgYEAx8xKLWD18oavkQKucVXR/vTb8OWX6qrKG6IFEtzxOAyaRXN7y/cB7rJdl91ytTvZ4djc3lz+Zj9n3DU3HTtj85MktyomawKNpSif4BMx1MzS7cMX24y8ixBzHhroCObu4h200AIWEs3/4HhafTBVLj8tY65WiPfvqrYQPuKAOesCgYEAh3K2zoC1xvkJnpgCyWCnblPh5fcX0Seatsy4EuEERjaTSY5t7uogD/uRbTzV/92CH1MOX5hYsQcDFxgaDZDBXVctcRQ2lQ4XeKzayRPZ142Ei+Wxz0kVfpzsWZPmfFFG23YGyAHRxfuiInF0SbVT8X/bkF38047a1hPeQUs/MAECgYBQLQebPCyWHTw4ycWsz06MrD/SZJ/Y2J5wBk1Y63aVEmGZ+ySzjbSlz8fFGGVemtztR3Qie1jPOSR5dpVeUqXiaaqzIeP2zzh+DVZSugEmLud55+8b+Fb0yy4W558za1BzRo53Zk7rTuUec82ELTARdeLF/IDXR/9SFutgAM6J7wKBgF/WfKsWeV++aRYXS7vsJqq9xM+P1y9JNcIUtItVA7eYe9vbm8/mQ5e1Qln45k1EgzzkcYBBVbuTF5d92xMAHLfdZUjRCDMc752b9B6i1pgPUnd8w1YDoYK7V/wVavOhXuNPc+btdItLFps0+eOa2NCmJ7G4ekqIAvrTRwmwKlJa";

#[derive(Clone)]
struct StoredKey {
    id: String,
    name: String,
    subject: String,
    secret: String,
    revoked: bool,
    created_at: i64,
    updated_at: i64,
}

#[derive(Default)]
pub(crate) struct MockClerkState {
    keys: Mutex<HashMap<String, StoredKey>>,
    next_seq: AtomicUsize,
    verify_calls: AtomicUsize,
}

impl MockClerkState {
    pub(crate) fn verify_calls(&self) -> usize {
        self.verify_calls.load(Ordering::SeqCst)
    }
}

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
            "kty": "RSA", "kid": KID, "use": "sig", "alg": "RS256",
            "n": URL_SAFE_NO_PAD.encode(&modulus),
            "e": URL_SAFE_NO_PAD.encode(&exponent),
        }]
    })
}

pub(crate) fn sign_jwt(claims: &Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(format!(r#"{{"alg":"RS256","typ":"JWT","kid":"{KID}"}}"#));
    let payload = URL_SAFE_NO_PAD.encode(claims.to_string());
    let input = format!("{header}.{payload}");
    let sig = signer().sign(input.as_bytes());
    format!("{input}.{}", URL_SAFE_NO_PAD.encode(&sig))
}

#[derive(Deserialize)]
struct CreateReq {
    subject: String,
    name: String,
}

#[derive(Deserialize)]
struct VerifyReq {
    secret: String,
}

#[derive(Deserialize)]
struct ListQuery {
    subject: Option<String>,
}

fn key_dto(entry: &StoredKey, include_secret: bool) -> Value {
    let mut map = serde_json::Map::new();
    map.insert("id".into(), Value::String(entry.id.clone()));
    map.insert("name".into(), Value::String(entry.name.clone()));
    map.insert("subject".into(), Value::String(entry.subject.clone()));
    map.insert("revoked".into(), Value::Bool(entry.revoked));
    map.insert("expired".into(), Value::Bool(false));
    map.insert("created_at".into(), Value::from(entry.created_at));
    map.insert("updated_at".into(), Value::from(entry.updated_at));
    if include_secret {
        map.insert("secret".into(), Value::String(entry.secret.clone()));
    }
    Value::Object(map)
}

async fn create_key(
    State(state): State<Arc<MockClerkState>>,
    Json(body): Json<CreateReq>,
) -> impl IntoResponse {
    let seq = state.next_seq.fetch_add(1, Ordering::SeqCst) + 1;
    let now_ms = af_core::clock::now().as_millisecond();
    let entry = StoredKey {
        id: format!("ak_id_{seq}"),
        name: body.name,
        subject: body.subject,
        secret: format!("ak_live_fixture_{seq:032x}"),
        revoked: false,
        created_at: now_ms,
        updated_at: now_ms,
    };
    let payload = key_dto(&entry, true);
    state
        .keys
        .lock()
        .expect("lock")
        .insert(entry.id.clone(), entry);
    (StatusCode::OK, Json(payload))
}

async fn list_keys(
    State(state): State<Arc<MockClerkState>>,
    Query(query): Query<ListQuery>,
) -> impl IntoResponse {
    let keys = state.keys.lock().expect("lock");
    let data: Vec<Value> = keys
        .values()
        .filter(|entry| query.subject.as_deref().is_none_or(|s| entry.subject == s))
        .map(|entry| key_dto(entry, false))
        .collect();
    let total = data.len();
    (
        StatusCode::OK,
        Json(json!({ "data": data, "total_count": total })),
    )
}

async fn get_key(
    State(state): State<Arc<MockClerkState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let keys = state.keys.lock().expect("lock");
    keys.get(&id).map_or_else(
        || StatusCode::NOT_FOUND.into_response(),
        |entry| (StatusCode::OK, Json(key_dto(entry, false))).into_response(),
    )
}

async fn verify_key(
    State(state): State<Arc<MockClerkState>>,
    Json(body): Json<VerifyReq>,
) -> impl IntoResponse {
    state.verify_calls.fetch_add(1, Ordering::SeqCst);
    let keys = state.keys.lock().expect("lock");
    let Some(entry) = keys.values().find(|entry| entry.secret == body.secret) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({ "errors": [{ "code": "api_key_not_found" }] })),
        )
            .into_response();
    };
    if entry.revoked {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({ "errors": [{ "code": "api_key_revoked" }] })),
        )
            .into_response();
    }
    (StatusCode::OK, Json(key_dto(entry, false))).into_response()
}

async fn revoke_key(
    State(state): State<Arc<MockClerkState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let mut keys = state.keys.lock().expect("lock");
    let Some(entry) = keys.get_mut(&id) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    entry.revoked = true;
    entry.updated_at = af_core::clock::now().as_millisecond();
    (StatusCode::OK, Json(key_dto(entry, false))).into_response()
}

async fn delete_key(
    State(state): State<Arc<MockClerkState>>,
    Path(id): Path<String>,
) -> impl IntoResponse {
    let mut keys = state.keys.lock().expect("lock");
    if keys.remove(&id).is_some() {
        (StatusCode::OK, Json(json!({ "id": id, "deleted": true }))).into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

pub(crate) async fn start() -> (String, Arc<MockClerkState>, tokio::task::JoinHandle<()>) {
    let state = Arc::new(MockClerkState::default());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind mock OIDC provider");
    let base = format!("http://{}", listener.local_addr().expect("provider addr"));
    let router = Router::new()
        .route("/.well-known/jwks.json", get(async || Json(jwks_json())))
        .route(
            "/v1/users/{sub}",
            get(async |Path(sub): Path<String>| match sub.as_str() {
                s if s == UNPROVISIONED_SUBJECT || s.starts_with(LIVE_SUBJECT) => (
                    StatusCode::OK,
                    Json(json!({
                        "id": sub,
                        "public_metadata": { "scopes": "apikey:admin" }
                    })),
                )
                    .into_response(),
                s if s.starts_with(SIGN_IN_SUBJECT) => (
                    StatusCode::OK,
                    Json(json!({
                        "id": sub,
                        "public_metadata": {
                            "scopes": "secret:read secret:write fleet:read fleet:write access:read access:write approval:resolve"
                        }
                    })),
                )
                    .into_response(),
                _ => StatusCode::NOT_FOUND.into_response(),
            }),
        )
        .route("/v1/api_keys", post(create_key).get(list_keys))
        .route("/v1/api_keys/verify", post(verify_key))
        .route("/v1/api_keys/{id}", get(get_key).delete(delete_key))
        .route("/v1/api_keys/{id}/revoke", post(revoke_key))
        .with_state(Arc::clone(&state));
    let handle = tokio::spawn(async move {
        axum::serve(listener, router)
            .await
            .expect("mock OIDC provider serves until aborted");
    });
    (base, state, handle)
}
