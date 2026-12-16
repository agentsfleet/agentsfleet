#![expect(
    clippy::expect_used,
    reason = "unit tests assert JWT helper invariants loudly"
)]

use af_crypto::signature::testing::Rs256Signer;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, encode};
use serde_json::json;

use super::jwt::{
    parse_unix_timestamp, strip_bearer_prefix, validate_hs256_jwt, validate_rs256_claims,
};
use super::{BearerHs256JwtVerifier, PlatformHmacVerifier, RegionalJwksJwtVerifier};

fn sign_rs256(signer: &Rs256Signer, kid: &str, payload: &serde_json::Value) -> String {
    let header = URL_SAFE_NO_PAD.encode(format!(r#"{{"alg":"RS256","typ":"JWT","kid":"{kid}"}}"#));
    let body = URL_SAFE_NO_PAD.encode(payload.to_string());
    let input = format!("{header}.{body}");
    let sig = signer.sign(input.as_bytes());
    format!("{input}.{}", URL_SAFE_NO_PAD.encode(sig))
}

#[test]
fn bearer_prefix_and_timestamp_normalization_handle_edge_cases() {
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

#[test]
fn hs256_jwt_validation_enforces_secret_alg_exp_and_nbf() {
    let secret = b"jira-client-secret";
    let now_secs = 1_700_000_000_i64;
    let now = Timestamp::from_second(now_secs).expect("timestamp");
    let key = EncodingKey::from_secret(secret).expect("non-empty secret");
    let valid = encode(
        &Header::new(Algorithm::HS256),
        &json!({ "exp": now_secs + 60, "nbf": now_secs - 10 }),
        &key,
    )
    .expect("hs256 token");
    validate_hs256_jwt(&valid, secret, now).expect("valid hs256 jwt");

    let no_claims = encode(
        &Header::new(Algorithm::HS256),
        &json!({ "iss": "jira" }),
        &key,
    )
    .expect("hs256 token without exp");
    validate_hs256_jwt(&no_claims, secret, now).expect("valid hs256 jwt without exp");

    // Wrong secret, wrong algorithm (HS384), expired exp, and future nbf all fail closed.
    assert!(validate_hs256_jwt(&valid, b"other-secret", now).is_err());
    let wrong_alg = encode(
        &Header::new(Algorithm::HS384),
        &json!({ "exp": now_secs + 60 }),
        &key,
    )
    .expect("hs384 token");
    assert!(validate_hs256_jwt(&wrong_alg, secret, now).is_err());
    let expired = encode(
        &Header::new(Algorithm::HS256),
        &json!({ "exp": now_secs - 30 }),
        &key,
    )
    .expect("expired token");
    assert!(validate_hs256_jwt(&expired, secret, now).is_err());
    let future_nbf = encode(
        &Header::new(Algorithm::HS256),
        &json!({ "nbf": now_secs + 60 }),
        &key,
    )
    .expect("future nbf token");
    assert!(validate_hs256_jwt(&future_nbf, secret, now).is_err());
    assert!(validate_hs256_jwt("not-a-jwt", secret, now).is_err());
}

#[test]
fn rs256_zoho_claims_enforce_signature_iss_aud_and_millisecond_exp() {
    let signer = Rs256Signer::generate();
    let (modulus, exponent) = signer.public_components();
    let key = DecodingKey::from_rsa_raw_components(&modulus, &exponent);
    let now_ms = 1_700_000_000_000_i64;
    let now = Timestamp::from_millisecond(now_ms).expect("timestamp");

    let valid = sign_rs256(
        &signer,
        "zoho-k1",
        &json!({
            "iss": "orgId:42",
            "aud": "webhookId:hook-9",
            "iat": now_ms - 1_000,
            "exp": now_ms + 60_000
        }),
    );
    validate_rs256_claims(&valid, &key, "orgId:42", "webhookId:hook-9", now)
        .expect("valid zoho rs256 jwt");

    // Wrong iss / aud / missing exp / expired ms exp / far-future iat / wrong key all fail closed.
    assert!(validate_rs256_claims(&valid, &key, "orgId:99", "webhookId:hook-9", now).is_err());
    assert!(validate_rs256_claims(&valid, &key, "orgId:42", "webhookId:other", now).is_err());

    let no_exp = sign_rs256(
        &signer,
        "zoho-k1",
        &json!({ "iss": "orgId:42", "aud": "webhookId:hook-9" }),
    );
    assert!(validate_rs256_claims(&no_exp, &key, "orgId:42", "webhookId:hook-9", now).is_err());

    let expired_ms = sign_rs256(
        &signer,
        "zoho-k1",
        &json!({ "iss": "orgId:42", "aud": "webhookId:hook-9", "exp": now_ms - 10_000 }),
    );
    assert!(validate_rs256_claims(&expired_ms, &key, "orgId:42", "webhookId:hook-9", now).is_err());

    let future_iat = sign_rs256(
        &signer,
        "zoho-k1",
        &json!({
            "iss": "orgId:42",
            "aud": "webhookId:hook-9",
            "iat": now_ms + 600_000,
            "exp": now_ms + 900_000
        }),
    );
    assert!(validate_rs256_claims(&future_iat, &key, "orgId:42", "webhookId:hook-9", now).is_err());

    let other_signer = Rs256Signer::generate();
    let forged = sign_rs256(
        &other_signer,
        "zoho-k1",
        &json!({ "iss": "orgId:42", "aud": "webhookId:hook-9", "exp": now_ms + 60_000 }),
    );
    assert!(validate_rs256_claims(&forged, &key, "orgId:42", "webhookId:hook-9", now).is_err());
}
