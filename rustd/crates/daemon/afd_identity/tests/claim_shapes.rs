//! Which claim shapes this daemon reads, proved on tokens it actually signed.
//!
//! The recorded tokens in `jwks_verify_negative_paths` verify a real signature
//! over a real key, which is what makes the negative paths there
//! meaningful — but they carry ONE payload, so no fixture can say what happens
//! to an array audience, or to a tenant claim at the top level rather than
//! nested. Reading claims off an unsigned token would prove nothing, because
//! this verifier refuses to read claims for a decision before the signature
//! verifies (which is itself a property, pinned over there).
//!
//! So these tests sign, with the throwaway `TEST_KEY_PKCS1_B64` in
//! `support::signing` — generated offline and never used in production.
//! `ring` signs as well as verifies, so this needs no crate the library does
//! not already link.
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use afd_auth::plane::Plane;
use afd_auth::scope::{Scope, parse_claim};
use afd_auth::verifier::{TokenUse, VerifyError};

use crate::support::signing::{
    AUDIENCE, CLI_CLIENT, ISSUER, KID, MCP_RESOURCE, NOT_EXPIRED, TENANT, WORKSPACE, sign, verify,
    verify_on, verify_signed_for, verify_with_header,
};

/// Signing works, so a failure below means the claim shape and nothing else.
#[test]
fn test_the_signing_fixture_produces_a_token_this_daemon_verifies() {
    let claims = verify(&format!(
        "{{\"sub\":\"user_x\",\"iss\":\"{ISSUER}\",\"aud\":\"{AUDIENCE}\",\"exp\":{NOT_EXPIRED}}}"
    ))
    .expect("a token this daemon signed and published a key for");
    assert_eq!(claims.subject.as_str(), "user_x");
}

/// Clerk adds a numeric `oiat` private protected-header parameter. It is not a
/// JWS parameter this daemon uses, so it must not prevent the verified RS256
/// signature and claims from reaching the policy reader.
#[test]
fn test_a_numeric_private_header_parameter_does_not_reject_a_clerk_token() {
    let header = format!("{{\"alg\":\"RS256\",\"kid\":\"{KID}\",\"oiat\":1704067400}}");
    let payload = format!(
        "{{\"sub\":\"user_x\",\"iss\":\"{ISSUER}\",\"aud\":\"{AUDIENCE}\",\"exp\":{NOT_EXPIRED}}}"
    );
    let claims = verify_with_header(&header, &payload).expect("a Clerk-shaped signed token");
    assert_eq!(claims.subject.as_str(), "user_x");
}

/// The tenant claim is read from `metadata`, which is where it actually is.
///
/// The signup writeback puts two keys into `public_metadata`, and the
/// session-token template projects `metadata.tenant_id`. A reader that looked
/// only at the top level would find the tenant on NO production token — every
/// dashboard session would authenticate and then be refused for having no
/// tenant. This is the test for that.
#[test]
fn test_the_tenant_claim_is_read_from_the_nested_metadata_object() {
    let claims = verify(&format!(
        "{{\"sub\":\"user_x\",\"iss\":\"{ISSUER}\",\"aud\":\"{AUDIENCE}\",\
          \"exp\":{NOT_EXPIRED},\"metadata\":{{\"tenant_id\":\"{TENANT}\",\
          \"workspace_id\":\"{WORKSPACE}\"}}}}"
    ))
    .expect("a valid token");

    assert_eq!(claims.tenant.expect("nested tenant").as_str(), TENANT);
    assert_eq!(
        claims.workspace_scope.expect("nested ceiling").as_str(),
        WORKSPACE
    );
}

/// A top-level projection wins over the nested one.
///
/// That order lets a template start projecting to the top level without both
/// readers having to change at once.
#[test]
fn test_a_top_level_tenant_claim_wins_over_the_nested_one() {
    let claims = verify(&format!(
        "{{\"sub\":\"user_x\",\"iss\":\"{ISSUER}\",\"aud\":\"{AUDIENCE}\",\
          \"exp\":{NOT_EXPIRED},\"tenant_id\":\"{TENANT}\",\
          \"metadata\":{{\"tenant_id\":\"{WORKSPACE}\"}}}}"
    ))
    .expect("a valid token");
    assert_eq!(claims.tenant.expect("top-level tenant").as_str(), TENANT);
}

/// An array audience is matched strictly — the shape half of providers send.
#[test]
fn test_an_array_audience_is_matched_strictly() {
    let claims = verify(&format!(
        "{{\"sub\":\"user_x\",\"iss\":\"{ISSUER}\",\
          \"aud\":[\"https://other.example\",\"{AUDIENCE}\"],\"exp\":{NOT_EXPIRED}}}"
    ))
    .expect("our audience is in the array");
    assert_eq!(claims.subject.as_str(), "user_x");

    // And an array that does NOT name us is refused, so the array form is not
    // an accidental way past a check the string form enforces.
    assert_eq!(
        verify(&format!(
            "{{\"sub\":\"user_x\",\"iss\":\"{ISSUER}\",\
              \"aud\":[\"https://other.example\",\"https://third.example\"],\
              \"exp\":{NOT_EXPIRED}}}"
        ))
        .expect_err("minted for other services"),
        VerifyError::AudienceMismatch
    );
}

/// Every shape of a missing or unusable audience claim is refused.
#[test]
fn test_an_absent_or_unusable_audience_is_refused() {
    for aud in [
        "",
        "\"aud\":null,",
        "\"aud\":[],",
        "\"aud\":123,",
        "\"aud\":{},",
    ] {
        let payload =
            format!("{{\"sub\":\"user_x\",\"iss\":\"{ISSUER}\",{aud}\"exp\":{NOT_EXPIRED}}}");
        assert_eq!(
            verify(&payload).expect_err("no usable audience"),
            VerifyError::AudienceMismatch,
            "{aud}"
        );
    }
}

/// A token with no `exp`, no `sub`, or a blank `sub` is refused.
///
/// Not `Malformed`: the token was well formed and validly signed. It simply
/// does not carry what a principal needs, and saying so distinctly is what
/// tells an operator to look at their claim template rather than their client.
#[test]
fn test_a_token_missing_a_required_claim_is_refused() {
    for payload in [
        // No expiry — a token that never expires is not one this daemon honours.
        format!("{{\"sub\":\"user_x\",\"iss\":\"{ISSUER}\",\"aud\":\"{AUDIENCE}\"}}"),
        // No subject.
        format!("{{\"iss\":\"{ISSUER}\",\"aud\":\"{AUDIENCE}\",\"exp\":{NOT_EXPIRED}}}"),
        // A subject that carries no identity.
        format!(
            "{{\"sub\":\"   \",\"iss\":\"{ISSUER}\",\"aud\":\"{AUDIENCE}\",\"exp\":{NOT_EXPIRED}}}"
        ),
    ] {
        assert_eq!(
            verify(&payload).expect_err("incomplete"),
            VerifyError::MissingClaim,
            "{payload}"
        );
    }
}

/// A payload that is not a JSON object is malformed, whatever it is signed with.
#[test]
fn test_a_non_object_payload_is_malformed() {
    for payload in ["[]", "\"a string\"", "42", "null"] {
        assert_eq!(
            verify(payload).expect_err("not a claim set"),
            VerifyError::Malformed,
            "{payload}"
        );
    }
}

/// The capability claim is read at the top level, and nowhere else.
///
/// A ladder that tried `OAuth2`'s `scope` BEFORE this one would let a token
/// carrying a standard `scope` claim silently supply a different capability
/// set on the authorisation path.
#[test]
fn test_the_capability_claim_is_read_from_one_place_only() {
    let held = verify(&format!(
        "{{\"sub\":\"user_x\",\"iss\":\"{ISSUER}\",\"aud\":\"{AUDIENCE}\",\
          \"exp\":{NOT_EXPIRED},\"scopes\":\"fleet:admin\"}}"
    ))
    .expect("a valid token")
    .scope_claim
    .expect("the claim is present");
    assert_eq!(parse_claim(&held), parse_claim(Scope::FleetAdmin.wire()));

    // A standard `scope` claim, and a nested one, grant nothing.
    for decoy in [
        "\"scope\":\"fleet:admin\"",
        "\"metadata\":{\"scopes\":\"fleet:admin\"}",
    ] {
        let claims = verify(&format!(
            "{{\"sub\":\"user_x\",\"iss\":\"{ISSUER}\",\"aud\":\"{AUDIENCE}\",\
              \"exp\":{NOT_EXPIRED},{decoy}}}"
        ))
        .expect("a valid token");
        assert!(
            claims.scope_claim.is_none(),
            "{decoy} must not supply capabilities"
        );
    }
}

/// A tenant claim that is not a version-7 identifier reads as absent.
///
/// Not fatal: the daemon refuses a principal with no tenant anyway, and failing
/// the whole verification would report a provisioning problem as a bad token.
///
/// This used to assert the same tolerance for `workspace_id` in the same token,
/// which quietly pinned a hole open: a ceiling of `42` verified with no ceiling
/// applied, which is the exact grant `UnreadableCeiling` exists to stop. The
/// ceiling half moved to `claim_authority_bounds`, where it now REFUSES, and
/// this keeps only the claim the tolerance was reasoned about.
#[test]
fn test_an_unparseable_identifier_claim_reads_as_absent() {
    let claims = verify(&format!(
        "{{\"sub\":\"user_x\",\"iss\":\"{ISSUER}\",\"aud\":\"{AUDIENCE}\",\
          \"exp\":{NOT_EXPIRED},\"tenant_id\":\"tenant_a\"}}"
    ))
    .expect("the token itself is fine");
    assert!(claims.tenant.is_none());
    assert!(claims.workspace_scope.is_none());
    assert_eq!(claims.issued_for, TokenUse::BrowserSession);
}

/// A `sub`, `iss` and `exp` that are fine, around the `aud` under test.
fn token_for(aud: &str, rest: &str) -> String {
    format!("{{\"sub\":\"user_x\",\"iss\":\"{ISSUER}\",\"aud\":{aud},\"exp\":{NOT_EXPIRED}{rest}}}")
}

/// A token for the configured CLI client is a CLI identity, and one naming
/// several audiences requires `azp == client_id` (OIDC Core §3.1.3.7).
#[test]
fn test_a_cli_id_token_is_a_cli_identity_and_enforces_azp() {
    let single = verify_on(Plane::Tenant, &token_for(&format!("\"{CLI_CLIENT}\""), ""))
        .expect("single aud cli token");
    assert_eq!(single.issued_for, TokenUse::CliIdentity);

    let several = format!("[\"{CLI_CLIENT}\",\"other\"]");
    assert_eq!(
        verify_on(Plane::Tenant, &token_for(&several, "")).expect_err("multi-aud requires azp"),
        VerifyError::AudienceMismatch
    );
    let azp = format!(",\"azp\":\"{CLI_CLIENT}\"");
    let with_azp =
        verify_on(Plane::Tenant, &token_for(&several, &azp)).expect("multi aud with azp");
    assert_eq!(with_azp.issued_for, TokenUse::CliIdentity);
}

/// The MCP server's address in `aud` admits a token on the MCP plane alone,
/// whatever else it names, and its absence admits one nowhere on that plane.
///
/// The two-audience rows are the ones that matter: without them a token could
/// be read as an app's on one plane and as the person's own on the other.
#[test]
fn an_audience_admits_a_token_on_one_plane_only() {
    let azp = format!(",\"azp\":\"{CLI_CLIENT}\"");
    let refused = Err(VerifyError::AudienceMismatch);
    for (aud, on_tenant, on_mcp) in [
        (
            format!("\"{AUDIENCE}\""),
            Ok(TokenUse::BrowserSession),
            refused,
        ),
        (
            format!("\"{CLI_CLIENT}\""),
            Ok(TokenUse::CliIdentity),
            refused,
        ),
        (
            format!("\"{MCP_RESOURCE}\""),
            refused,
            Ok(TokenUse::McpGrant),
        ),
        (
            format!("[\"{MCP_RESOURCE}\"]"),
            refused,
            Ok(TokenUse::McpGrant),
        ),
        (
            format!("[\"{AUDIENCE}\",\"{MCP_RESOURCE}\"]"),
            refused,
            Ok(TokenUse::McpGrant),
        ),
        (
            format!("[\"{CLI_CLIENT}\",\"{MCP_RESOURCE}\"]"),
            refused,
            Ok(TokenUse::McpGrant),
        ),
        (format!("\"{MCP_RESOURCE}/\""), refused, refused),
    ] {
        let verdict =
            |plane| verify_on(plane, &token_for(&aud, &azp)).map(|claims| claims.issued_for);
        assert_eq!(verdict(Plane::Tenant), on_tenant, "tenant plane, aud {aud}");
        assert_eq!(verdict(Plane::Mcp), on_mcp, "MCP plane, aud {aud}");
    }
}

/// A grant is read from the standard `scope` claim, and never from `scopes`.
#[test]
fn an_mcp_grant_reads_the_standard_scope_claim() {
    let aud = format!("\"{MCP_RESOURCE}\"");
    let read = |rest: &str| {
        verify_on(Plane::Mcp, &token_for(&aud, rest))
            .expect("a token for this server")
            .scope_claim
    };
    assert_eq!(
        read(",\"scope\":\"openid fleet:read\",\"scopes\":\"fleet:admin\"").as_deref(),
        Some("openid fleet:read")
    );
    assert_eq!(read(",\"scopes\":\"fleet:read\""), None);
    assert_eq!(read(",\"scope\":[\"fleet:read\"]"), None);
}

/// With no MCP server configured, no token is admitted on its plane.
#[test]
fn an_unset_resource_admits_no_token_on_the_mcp_plane() {
    let token = sign(&token_for(&format!("\"{MCP_RESOURCE}\""), ""));
    assert_eq!(
        verify_signed_for(Plane::Mcp, &token).expect_err("no server to be issued for"),
        VerifyError::AudienceMismatch
    );
}
