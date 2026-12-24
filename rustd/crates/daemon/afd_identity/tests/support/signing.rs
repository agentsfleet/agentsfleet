//! Signing real tokens with a throwaway test key.
//!
//! Shared because reading claims off an UNSIGNED token would prove nothing —
//! this verifier refuses to read a claim for a decision before the signature
//! verifies, so any test about claim shape has to get past the signature first.
//! One fixture, so two test targets cannot drift in what they consider a
//! well-formed token.
//!
//! The key, `TEST_KEY_PKCS1_B64`, was generated offline and is never used in
//! production.
//!
//! The allow sits HERE rather than on each suite that includes it. Every test
//! file carries its own copy for its own body, but `identity_suite` declares
//! `support` once at the crate root, so a suite's inner attribute never reaches
//! this module — the lint would fire on shared scaffolding no test file owns.
#![expect(
    clippy::expect_used,
    reason = "test support: an unmet precondition should fail the test loudly"
)]

use std::sync::Arc;

use af_core::clock::{Clock, FixedClock};
use af_crypto::signature::testing::Rs256Signer;
use afd_auth::credential::Presented;
use afd_auth::plane::Plane;
use afd_auth::verifier::{TokenVerifier, VerifiedClaims, VerifyError};
use afd_identity::{JwksVerifier, StaticKeySet, VerifierConfig};
use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};

/// The instant every verification below is judged at.
///
/// Named because two test targets assert time bounds against it: `exp` and
/// `nbf` are only meaningful relative to a clock a test can state.
pub(crate) const NOW: jiff::Timestamp = jiff::Timestamp::constant(NOW_S, 0);
/// The same instant in seconds, which is the unit both time claims carry.
pub(crate) const NOW_S: i64 = 1_704_067_400;

/// A throwaway 2048-bit RSA key as PKCS#1 DER, base64 without PEM armor.
pub(crate) const TEST_KEY_PKCS1_B64: &str = "MIIEowIBAAKCAQEAxBs4iJWrDhpuy4GQyfrQhtnrXhzEM86cswmwrs9ouW5S4cCi+yzb+xsMZrK2n1AkVkep6c56My6P/13awSMYdtejrSs/b71W+iE83XSWPJJI4sjzUJ0UEU/AQMiMW6LVmWU55n25NyhVOrLxqO3DI5Kb6qlCxDL1yXgyKEmls1e0qXQD2kigsJp6QhcxXgPhAX6wUL0nhSUACPFG468iRU3DLR66dAsTcy7FjNWxh8ljC8ScM9Rm6yNo9i9CGTQQIRwAolMpIMcSxpBKEIhZpwkiEgtwkSvI1s+u5GxSZ6IyBM9tooyb1TlRsWhYm9pkrroGeG0Y3YSdZawXOWrEUwIDAQABAoIBAFC5J8dJXJU8mjjZB6GsxeOMlo8x5i2xMd2c8oayx9f0qtdUtYIREChIFQ29KOFhWuPNMgsVPEYPN6UVnDN+X9ajozNoJv+2/7OMtQIvuJwMV0ZLE6UuU5Fgs7G3G9eoqqYu/et7+x7SUmsMN9+ip33gHqA0tlAO7g/Vk0f0MOomSYGg85ClU9tUVqWS9WOZk7dDcF0zmXDG2aoZEE0oSV62ysQqtkX6ClC2XX4ZtiaBrPGEMB5yxNr6uPiHj7p0IAJtpxRa7jJ5ylWMYqqYGVsGBRkxYsFIDfXs79oxrs9Jf93wZ7A/yyhgWgU9B05LiO8jZ29VlMyu2BqgvP6ITzECgYEA+0UWu8O9vKEMOq2w8AZh9rDQL/L/mJNVFwKok6j6uBQgdvgN5M/ga8tfXj+PR8slFBhydDj80lESxNWwgTzcn7bNglSxdV4A+gCa01o5W6XE0mSe/hug+7pIR2wO9UYNT0gh10Av0xyUn62dLq2qBT60D0HzX57x5Axv6+Ua3TkCgYEAx8xKLWD18oavkQKucVXR/vTb8OWX6qrKG6IFEtzxOAyaRXN7y/cB7rJdl91ytTvZ4djc3lz+Zj9n3DU3HTtj85MktyomawKNpSif4BMx1MzS7cMX24y8ixBzHhroCObu4h200AIWEs3/4HhafTBVLj8tY65WiPfvqrYQPuKAOesCgYEAh3K2zoC1xvkJnpgCyWCnblPh5fcX0Seatsy4EuEERjaTSY5t7uogD/uRbTzV/92CH1MOX5hYsQcDFxgaDZDBXVctcRQ2lQ4XeKzayRPZ142Ei+Wxz0kVfpzsWZPmfFFG23YGyAHRxfuiInF0SbVT8X/bkF38047a1hPeQUs/MAECgYBQLQebPCyWHTw4ycWsz06MrD/SZJ/Y2J5wBk1Y63aVEmGZ+ySzjbSlz8fFGGVemtztR3Qie1jPOSR5dpVeUqXiaaqzIeP2zzh+DVZSugEmLud55+8b+Fb0yy4W558za1BzRo53Zk7rTuUec82ELTARdeLF/IDXR/9SFutgAM6J7wKBgF/WfKsWeV++aRYXS7vsJqq9xM+P1y9JNcIUtItVA7eYe9vbm8/mQ5e1Qln45k1EgzzkcYBBVbuTF5d92xMAHLfdZUjRCDMc752b9B6i1pgPUnd8w1YDoYK7V/wVavOhXuNPc+btdItLFps0+eOa2NCmJ7G4ekqIAvrTRwmwKlJa";

pub(crate) const KID: &str = "signing-fixture";
pub(crate) const ISSUER: &str = "https://clerk.dev.agentsfleet.net";
pub(crate) const AUDIENCE: &str = "https://api.agentsfleet.net";
/// The MCP server's address, which a token issued for it names as `aud`.
pub(crate) const MCP_RESOURCE: &str = "https://mcp.agentsfleet.net/mcp";
/// The public client the CLI signs in through.
pub(crate) const CLI_CLIENT: &str = "cli_client_123";
/// A valid version-7 identifier — the shape a tenant claim must have.
pub(crate) const TENANT: &str = "0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a5b";
pub(crate) const WORKSPACE: &str = "0199a1b2-c3d4-7e5f-8a9b-0c1d2e3f4a7d";
/// Far in the future, so nothing here is about expiry.
pub(crate) const NOT_EXPIRED: i64 = 4_102_444_800;

pub(crate) fn key_pair() -> Rs256Signer {
    let der = STANDARD
        .decode(TEST_KEY_PKCS1_B64)
        .expect("the fixture key is base64");
    Rs256Signer::from_pkcs1_der(&der)
}

/// A key set publishing the signing key's own public components.
pub(crate) fn key_set() -> String {
    let (modulus, exponent) = key_pair().public_components();
    let n = URL_SAFE_NO_PAD.encode(&modulus);
    let e = URL_SAFE_NO_PAD.encode(&exponent);
    format!("{{\"keys\":[{{\"kty\":\"RSA\",\"kid\":\"{KID}\",\"n\":\"{n}\",\"e\":\"{e}\"}}]}}")
}

/// Signs `payload` into a compact RS256 token.
pub(crate) fn sign(payload: &str) -> Presented {
    sign_with_header(
        &format!("{{\"alg\":\"RS256\",\"typ\":\"JWT\",\"kid\":\"{KID}\"}}"),
        payload,
    )
}

/// Signs `payload` with the supplied protected header.
pub(crate) fn sign_with_header(header: &str, payload: &str) -> Presented {
    let header = URL_SAFE_NO_PAD.encode(header);
    let body = URL_SAFE_NO_PAD.encode(payload);
    let signing_input = format!("{header}.{body}");

    let signature = key_pair().sign(signing_input.as_bytes());

    Presented::new(&format!(
        "{signing_input}.{}",
        URL_SAFE_NO_PAD.encode(&signature)
    ))
    .expect("a non-blank token")
}

pub(crate) fn verify(payload: &str) -> Result<VerifiedClaims, VerifyError> {
    verify_at(payload, NOW)
}

/// Verifies a fixture token that carries the supplied protected header.
pub(crate) fn verify_with_header(
    header: &str,
    payload: &str,
) -> Result<VerifiedClaims, VerifyError> {
    verify_signed_at(&sign_with_header(header, payload), NOW)
}

/// The same, judged at a caller-chosen instant.
///
/// Separate entry point rather than a defaulted argument so the tests that do
/// not care about time keep reading as tests about claim shape.
pub(crate) fn verify_at(
    payload: &str,
    now: jiff::Timestamp,
) -> Result<VerifiedClaims, VerifyError> {
    verify_signed_at(&sign(payload), now)
}

/// Verifies one already-signed fixture token at a stated instant.
fn verify_signed_at(
    token: &Presented,
    now: jiff::Timestamp,
) -> Result<VerifiedClaims, VerifyError> {
    let config = VerifierConfig::new(ISSUER, AUDIENCE);
    block_on(verifier(config, now).verify(Plane::Tenant, token))
}

/// Verifies `token` for `plane` in a deployment that serves no MCP endpoint.
pub(crate) fn verify_signed_for(
    plane: Plane,
    token: &Presented,
) -> Result<VerifiedClaims, VerifyError> {
    block_on(verifier(VerifierConfig::new(ISSUER, AUDIENCE), NOW).verify(plane, token))
}

/// Verifies `payload` for `plane`, with every kind of audience configured.
pub(crate) fn verify_on(plane: Plane, payload: &str) -> Result<VerifiedClaims, VerifyError> {
    verify_configured(plane, &sign(payload))
}

/// [`verify_on`], for a token that carries the supplied protected header.
pub(crate) fn verify_typed(
    plane: Plane,
    header: &str,
    payload: &str,
) -> Result<VerifiedClaims, VerifyError> {
    verify_configured(plane, &sign_with_header(header, payload))
}

fn verify_configured(plane: Plane, token: &Presented) -> Result<VerifiedClaims, VerifyError> {
    let config = VerifierConfig::new(ISSUER, AUDIENCE)
        .with_client_id(Some(CLI_CLIENT.into()))
        .with_mcp_resource(Some(MCP_RESOURCE.into()));
    block_on(verifier(config, NOW).verify(plane, token))
}

/// A verifier over the fixture key set, judging at `now`.
fn verifier(config: VerifierConfig, now: jiff::Timestamp) -> JwksVerifier<StaticKeySet> {
    JwksVerifier::new(
        StaticKeySet::new(key_set().into_bytes()),
        config,
        Arc::new(FixedClock::at(now)) as Arc<dyn Clock>,
    )
}

/// Drives `future` to its end on a runtime of its own.
fn block_on<F: Future>(future: F) -> F::Output {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("a current-thread runtime")
        .block_on(future)
}
