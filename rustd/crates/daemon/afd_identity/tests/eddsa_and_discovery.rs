//! `EdDSA` (`Ed25519`) verification, key-set filtering, and cross-algorithm rejection.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;

use af_core::clock::{Clock, FixedClock};
use af_crypto::signature::testing::Ed25519Signer;
use afd_auth::credential::Presented;
use afd_auth::plane::Plane;
use afd_auth::verifier::{TokenUse, TokenVerifier as _, VerifiedProfile, VerifyError};
use afd_identity::{JwkKeySet, JwksVerifier, StaticKeySet, VerifierConfig};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use crate::support::signing::{
    AUDIENCE, CLI_CLIENT, ISSUER, KID, MCP_RESOURCE, NOT_EXPIRED, NOW, key_pair,
    key_set as rsa_key_set, sign_with_header as sign_rsa,
};

const ED_KID: &str = "ed25519-fixture";

fn ed_jwk(signer: &Ed25519Signer, kid: &str, extra: &str) -> String {
    let x = URL_SAFE_NO_PAD.encode(signer.public_key_bytes());
    format!(
        "{{\"keys\":[{{\"kty\":\"OKP\",\"crv\":\"Ed25519\",\"kid\":\"{kid}\",\"x\":\"{x}\"{extra}}}]}}"
    )
}

fn sign_ed(signer: &Ed25519Signer, header: &str, payload: &str) -> Presented {
    let h = URL_SAFE_NO_PAD.encode(header);
    let p = URL_SAFE_NO_PAD.encode(payload);
    let input = format!("{h}.{p}");
    let sig = URL_SAFE_NO_PAD.encode(signer.sign(input.as_bytes()));
    Presented::new(&format!("{input}.{sig}")).expect("signed EdDSA token")
}

fn verifier_for(jwks: String) -> JwksVerifier<StaticKeySet> {
    let config = VerifierConfig::new(ISSUER, AUDIENCE)
        .with_client_id(Some(CLI_CLIENT.into()))
        .with_mcp_resource(Some(MCP_RESOURCE.into()));
    JwksVerifier::new(
        StaticKeySet::new(jwks.into_bytes()),
        config,
        Arc::new(FixedClock::at(NOW)) as Arc<dyn Clock>,
    )
}

#[test]
fn a_key_set_keeps_rsa_and_ed25519_keys() {
    let signer = Ed25519Signer::generate();
    let (rsa_n, rsa_e) = key_pair().public_components();
    let n_b64 = URL_SAFE_NO_PAD.encode(&rsa_n);
    let e_b64 = URL_SAFE_NO_PAD.encode(&rsa_e);
    let ed_x = URL_SAFE_NO_PAD.encode(signer.public_key_bytes());
    let mixed = serde_json::json!({
        "keys": [
            { "kty": "RSA", "use": "sig", "alg": "RS256", "kid": "k-rs256", "n": n_b64, "e": e_b64 },
            { "kty": "RSA", "use": "sig", "alg": "RS384", "kid": "k-rs384", "n": n_b64, "e": e_b64 },
            { "kty": "OKP", "use": "sig", "alg": "EdDSA", "crv": "Ed25519", "kid": "k-ed", "x": ed_x },
            { "kty": "OKP", "use": "sig", "alg": "EdDSA", "crv": "X25519", "kid": "k-x25519", "x": ed_x },
        ]
    });
    let parsed = JwkKeySet::parse(mixed.to_string().as_bytes()).expect("mixed key set parses");
    assert_eq!(parsed.len(), 2);
    assert_eq!(parsed.rejected(), 2);
    assert!(parsed.find("k-rs256").is_some());
    assert!(parsed.find("k-ed").is_some());
    assert!(parsed.find("k-rs384").is_none());
    assert!(parsed.find("k-x25519").is_none());

    // Malformed Ed25519 x coordinate (16 bytes instead of 32) and alg mismatch are rejected.
    let short_x = URL_SAFE_NO_PAD.encode([1_u8; 16]);
    for bad_jwks in [
        format!(
            "{{\"keys\":[{{\"kty\":\"OKP\",\"crv\":\"Ed25519\",\"kid\":\"{ED_KID}\",\"x\":\"{short_x}\"}}]}}"
        ),
        format!(
            "{{\"keys\":[{{\"kty\":\"OKP\",\"crv\":\"Ed25519\",\"alg\":\"RS256\",\"kid\":\"{ED_KID}\",\"x\":\"{ed_x}\"}}]}}"
        ),
    ] {
        assert_eq!(
            JwkKeySet::parse(bad_jwks.as_bytes()).expect_err("invalid Ed25519 key rejected"),
            VerifyError::KeySetUnavailable
        );
    }
}

#[tokio::test]
async fn an_eddsa_token_is_verified_with_its_key() {
    let signer = Ed25519Signer::generate();
    let other = Ed25519Signer::generate();
    let verifier = verifier_for(ed_jwk(
        &signer,
        ED_KID,
        ",\"alg\":\"EdDSA\",\"use\":\"sig\"",
    ));

    let mcp_header = format!("{{\"alg\":\"EdDSA\",\"typ\":\"at+jwt\",\"kid\":\"{ED_KID}\"}}");
    let mcp_payload = format!(
        "{{\"sub\":\"user_rauthy_1\",\"iss\":\"{ISSUER}\",\"aud\":\"{MCP_RESOURCE}\",\"scope\":\"fleet:read\",\"exp\":{NOT_EXPIRED}}}"
    );
    let good = sign_ed(&signer, &mcp_header, &mcp_payload);
    let mcp_claims = verifier
        .verify(Plane::Mcp, &good)
        .await
        .expect("valid EdDSA MCP token verifies");
    assert_eq!(mcp_claims.issued_for, TokenUse::McpGrant);
    assert_eq!(mcp_claims.subject.as_str(), "user_rauthy_1");

    // Flipping one byte of a valid EdDSA signature yields SignatureInvalid.
    let mut parts = good.expose().split('.');
    let (h_seg, p_seg, sig_seg) = (
        parts.next().expect("h"),
        parts.next().expect("p"),
        parts.next().expect("s"),
    );
    let mut sig_bytes = URL_SAFE_NO_PAD.decode(sig_seg).expect("sig bytes");
    *sig_bytes.first_mut().expect("non-empty signature") ^= 0x01;
    let flipped = Presented::new(&format!(
        "{h_seg}.{p_seg}.{}",
        URL_SAFE_NO_PAD.encode(&sig_bytes)
    ))
    .expect("flipped token");
    assert_eq!(
        verifier.verify(Plane::Mcp, &flipped).await,
        Err(VerifyError::SignatureInvalid)
    );
    assert_eq!(
        verifier
            .verify(Plane::Mcp, &sign_ed(&other, &mcp_header, &mcp_payload))
            .await,
        Err(VerifyError::SignatureInvalid)
    );

    // Verified email lifts into VerifiedProfile; unverified email never does.
    let cli_header = format!("{{\"alg\":\"EdDSA\",\"typ\":\"JWT\",\"kid\":\"{ED_KID}\"}}");
    let cli_payload = format!(
        "{{\"sub\":\"user_rauthy_1\",\"iss\":\"{ISSUER}\",\"aud\":\"{CLI_CLIENT}\",\"azp\":\"{CLI_CLIENT}\",\"email\":\"ada@example.test\",\"email_verified\":true,\"name\":\"Ada\",\"exp\":{NOT_EXPIRED}}}"
    );
    let cli_claims = verifier
        .verify(Plane::Tenant, &sign_ed(&signer, &cli_header, &cli_payload))
        .await
        .expect("valid EdDSA CLI id_token verifies");
    assert_eq!(cli_claims.issued_for, TokenUse::CliIdentity);
    assert_eq!(
        cli_claims.profile,
        Some(VerifiedProfile {
            email: "ada@example.test".into(),
            display_name: Some("Ada".into()),
        })
    );

    let unverified_payload = format!(
        "{{\"sub\":\"user_rauthy_1\",\"iss\":\"{ISSUER}\",\"aud\":\"{CLI_CLIENT}\",\"email\":\"spoof@example.test\",\"email_verified\":false,\"exp\":{NOT_EXPIRED}}}"
    );
    let unverified = verifier
        .verify(
            Plane::Tenant,
            &sign_ed(&signer, &cli_header, &unverified_payload),
        )
        .await
        .expect("token still verifies");
    assert_eq!(unverified.profile, None);
}

#[tokio::test]
async fn a_header_must_name_its_keys_algorithm() {
    let signer = Ed25519Signer::generate();
    let ed_verifier = verifier_for(ed_jwk(&signer, ED_KID, ""));
    let rsa_verifier = verifier_for(rsa_key_set());
    let payload = format!(
        "{{\"sub\":\"user_rauthy_1\",\"iss\":\"{ISSUER}\",\"aud\":\"{CLI_CLIENT}\",\"exp\":{NOT_EXPIRED}}}"
    );

    // EdDSA header naming an RSA key is refused.
    let rsa_kid_ed_header = format!("{{\"alg\":\"EdDSA\",\"typ\":\"JWT\",\"kid\":\"{KID}\"}}");
    assert_eq!(
        rsa_verifier
            .verify(
                Plane::Tenant,
                &sign_ed(&signer, &rsa_kid_ed_header, &payload)
            )
            .await,
        Err(VerifyError::UnsupportedAlgorithm)
    );

    // RS256 header naming an Ed25519 key is refused.
    let ed_kid_rsa_header = format!("{{\"alg\":\"RS256\",\"typ\":\"JWT\",\"kid\":\"{ED_KID}\"}}");
    assert_eq!(
        ed_verifier
            .verify(Plane::Tenant, &sign_rsa(&ed_kid_rsa_header, &payload))
            .await,
        Err(VerifyError::UnsupportedAlgorithm)
    );
}
