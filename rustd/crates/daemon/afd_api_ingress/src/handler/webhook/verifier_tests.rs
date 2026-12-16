#![expect(
    clippy::expect_used,
    reason = "unit tests assert JWT helper invariants loudly"
)]

use af_core::error_code;
use af_crypto::signature::testing::Rs256Signer;
use axum::response::IntoResponse as _;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use http::StatusCode;
use jiff::Timestamp;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, encode};
use serde_json::{Value, json};

use super::jwt::{
    parse_unix_timestamp, strip_bearer_prefix, validate_hs256_jwt, validate_rs256_claims,
};
use super::{BearerHs256JwtVerifier, PlatformHmacVerifier, RegionalJwksJwtVerifier};
use crate::handler::Refusal;

fn sign_rs256(signer: &Rs256Signer, kid: &str, payload: &Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(format!(r#"{{"alg":"RS256","typ":"JWT","kid":"{kid}"}}"#));
    let body = URL_SAFE_NO_PAD.encode(payload.to_string());
    let input = format!("{header}.{body}");
    let sig = signer.sign(input.as_bytes());
    format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig))
}

async fn assert_refusal_code(
    result: Result<(), Refusal>,
    expected_status: StatusCode,
    expected_code: &str,
) {
    let err = result.expect_err("must fail closed");
    let response = err.into_response();
    assert_eq!(response.status(), expected_status);
    let bytes = axum::body::to_bytes(response.into_body(), 16 * 1024)
        .await
        .expect("problem body");
    let problem: Value = serde_json::from_slice(&bytes).expect("problem JSON");
    assert_eq!(
        problem.get("error_code").and_then(Value::as_str),
        Some(expected_code)
    );
}

#[test]
fn bearer_prefix_and_timestamp_parsing_handle_edge_cases() {
    assert_eq!(
        strip_bearer_prefix("Bearer abc.def.ghi"),
        Some("abc.def.ghi")
    );
    assert_eq!(strip_bearer_prefix("bearer  tok "), Some("tok"));
    assert_eq!(strip_bearer_prefix("Basic abc"), None);
    assert_eq!(strip_bearer_prefix("Bearer   "), None);
    assert_eq!(
        parse_unix_timestamp(1_700_000_000),
        Timestamp::from_second(1_700_000_000).ok()
    );
    assert_eq!(
        parse_unix_timestamp(1_700_000_000_123),
        Timestamp::from_millisecond(1_700_000_000_123).ok()
    );
    assert_eq!(parse_unix_timestamp(i64::MIN), None);
    assert!(
        format!(
            "{:?}",
            PlatformHmacVerifier::new(af_webhook::Scheme::BodyHexBare)
        )
        .contains("PlatformHmacVerifier")
    );
    assert!(format!("{:?}", BearerHs256JwtVerifier::new(None)).contains("BearerHs256JwtVerifier"));
    assert!(
        format!("{:?}", RegionalJwksJwtVerifier::zoho_desk()).contains("RegionalJwksJwtVerifier")
    );
}

#[tokio::test]
async fn hs256_jwt_accepts_valid_and_rejects_bad_signature_or_alg() {
    let secret = b"jira-client-secret";
    let now_secs = 1_700_000_000_i64;
    let now = Timestamp::from_second(now_secs).expect("timestamp");
    let key = EncodingKey::from_secret(secret).expect("non-empty secret");
    let valid = encode(
        &Header::new(Algorithm::HS256),
        &json!({ "exp": now_secs + 60, "nbf": now_secs - 10, "iat": now_secs - 5 }),
        &key,
    )
    .expect("hs256 token");
    validate_hs256_jwt(&valid, secret, now).expect("valid hs256 jwt");

    assert_refusal_code(
        validate_hs256_jwt(&valid, b"other-secret", now),
        StatusCode::UNAUTHORIZED,
        error_code::WEBHOOK_SIGNATURE_INVALID.as_str(),
    )
    .await;
    assert_refusal_code(
        validate_hs256_jwt(&valid, b"", now),
        StatusCode::UNAUTHORIZED,
        error_code::WEBHOOK_CREDENTIAL_NOT_CONFIGURED.as_str(),
    )
    .await;
    let wrong_alg = encode(
        &Header::new(Algorithm::HS384),
        &json!({ "exp": now_secs + 60 }),
        &key,
    )
    .expect("hs384 token");
    assert_refusal_code(
        validate_hs256_jwt(&wrong_alg, secret, now),
        StatusCode::UNAUTHORIZED,
        error_code::WEBHOOK_SIGNATURE_INVALID.as_str(),
    )
    .await;
    assert_refusal_code(
        validate_hs256_jwt("not-a-jwt", secret, now),
        StatusCode::UNAUTHORIZED,
        error_code::WEBHOOK_SIGNATURE_INVALID.as_str(),
    )
    .await;
}

#[tokio::test]
async fn hs256_jwt_requires_exp_and_rejects_stale_or_future_time_claims() {
    let secret = b"jira-client-secret";
    let now_secs = 1_700_000_000_i64;
    let now = Timestamp::from_second(now_secs).expect("timestamp");
    let key = EncodingKey::from_secret(secret).expect("non-empty secret");
    let stale = error_code::WEBHOOK_TIMESTAMP_STALE.as_str();

    for payload in [
        json!({ "iss": "jira" }),
        json!({ "exp": now_secs }),
        json!({ "exp": now_secs - 1 }),
        json!({ "exp": i64::MAX }),
        json!({ "exp": now_secs + 60, "nbf": now_secs + 60 }),
        json!({ "exp": now_secs + 60, "nbf": i64::MIN }),
        json!({ "exp": now_secs + 600, "iat": now_secs + 600 }),
        json!({ "exp": now_secs + 60, "iat": i64::MIN }),
    ] {
        let tok = encode(&Header::new(Algorithm::HS256), &payload, &key).expect("tok");
        assert_refusal_code(
            validate_hs256_jwt(&tok, secret, now),
            StatusCode::UNAUTHORIZED,
            stale,
        )
        .await;
    }
}

#[tokio::test]
async fn rs256_zoho_claims_accept_valid_and_reject_identity_or_key_mismatch() {
    let signer = Rs256Signer::generate();
    let (modulus, exponent) = signer.public_components();
    let key = DecodingKey::from_rsa_raw_components(&modulus, &exponent);
    let now_ms = 1_700_000_000_000_i64;
    let now = Timestamp::from_millisecond(now_ms).expect("timestamp");
    let bad_sig = error_code::WEBHOOK_SIGNATURE_INVALID.as_str();

    let valid = sign_rs256(
        &signer,
        "zoho-k1",
        &json!({
            "iss": "orgId:42", "aud": "webhookId:hook-9",
            "nbf": now_ms - 1_000, "iat": now_ms - 1_000, "exp": now_ms + 60_000
        }),
    );
    validate_rs256_claims(&valid, &key, "orgId:42", "webhookId:hook-9", now)
        .expect("valid zoho rs256 jwt");
    assert_refusal_code(
        validate_rs256_claims(&valid, &key, "orgId:99", "webhookId:hook-9", now),
        StatusCode::UNAUTHORIZED,
        bad_sig,
    )
    .await;
    assert_refusal_code(
        validate_rs256_claims(&valid, &key, "orgId:42", "webhookId:other", now),
        StatusCode::UNAUTHORIZED,
        bad_sig,
    )
    .await;
    let forged = sign_rs256(
        &Rs256Signer::generate(),
        "zoho-k1",
        &json!({ "iss": "orgId:42", "aud": "webhookId:hook-9", "exp": now_ms + 60_000 }),
    );
    assert_refusal_code(
        validate_rs256_claims(&forged, &key, "orgId:42", "webhookId:hook-9", now),
        StatusCode::UNAUTHORIZED,
        bad_sig,
    )
    .await;
}

#[tokio::test]
async fn rs256_zoho_claims_reject_missing_expired_or_future_time_claims() {
    let signer = Rs256Signer::generate();
    let (modulus, exponent) = signer.public_components();
    let key = DecodingKey::from_rsa_raw_components(&modulus, &exponent);
    let now_ms = 1_700_000_000_000_i64;
    let now = Timestamp::from_millisecond(now_ms).expect("timestamp");
    let stale = error_code::WEBHOOK_TIMESTAMP_STALE.as_str();

    for payload in [
        json!({ "iss": "orgId:42", "aud": "webhookId:hook-9" }),
        json!({ "iss": "orgId:42", "aud": "webhookId:hook-9", "exp": now_ms }),
        json!({ "iss": "orgId:42", "aud": "webhookId:hook-9", "exp": now_ms - 1_000 }),
        json!({ "iss": "orgId:42", "aud": "webhookId:hook-9", "nbf": now_ms + 5_000, "exp": now_ms + 60_000 }),
        json!({ "iss": "orgId:42", "aud": "webhookId:hook-9", "iat": now_ms + 600_000, "exp": now_ms + 900_000 }),
    ] {
        let tok = sign_rs256(&signer, "zoho-k1", &payload);
        assert_refusal_code(
            validate_rs256_claims(&tok, &key, "orgId:42", "webhookId:hook-9", now),
            StatusCode::UNAUTHORIZED,
            stale,
        )
        .await;
    }
}
