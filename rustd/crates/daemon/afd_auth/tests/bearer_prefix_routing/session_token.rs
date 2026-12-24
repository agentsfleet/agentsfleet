//! Header parsing, browser session tokens, and CLI OAuth `id_token` paths.

use af_core::id::Uuid7;
use af_wire::paths::RUNNER_TOKEN_PREFIX;
use afd_auth::authenticate::Registry;
use afd_auth::capability::NoCapabilitySource;
use afd_auth::credential::TENANT_API_KEY_PREFIX;
use afd_auth::digest::{DIGEST_HEX_LEN, Digest};
use afd_auth::error::Error;
use afd_auth::mock::{
    MockAccounts, MockApiKeyVerifier, MockCapabilities, MockRunners, MockVerifier,
};
use afd_auth::plane::Plane;
use afd_auth::principal::PersonCredential;
use afd_auth::scope::{Scope, parse_claim};
use afd_auth::verifier::{NoVerifier, TokenUse, VerifiedClaims, VerifyError};

use super::{BODY, TENANT, WORKSPACE, block_on, present, subject, uuid, verified_key};

// ── Header parsing & digests ─────────────────────────────────────────────

#[test]
fn test_every_unusable_header_lands_in_one_refusal() {
    let registry = Registry::new(
        Plane::Tenant,
        MockRunners::new(),
        MockAccounts::new(),
        NoCapabilitySource,
        NoVerifier,
    );
    for header in [
        "",
        "Bearer",
        "Bearer ",
        "Bearer \t\r\n",
        "bearer abc",
        "Basic abc",
    ] {
        let refused = block_on(registry.authenticate_header(header))
            .expect_err("an unusable header authenticates nothing");
        assert_eq!(refused, Error::InvalidOrMissingToken, "{header:?}");
    }
}

#[test]
fn test_a_usable_header_reaches_the_same_verdict_as_its_credential() {
    let raw = format!("{TENANT_API_KEY_PREFIX}{BODY}");
    let key = present(&raw);
    let registry = Registry::with_api_keys(
        Plane::Tenant,
        MockRunners::new(),
        MockAccounts::new().with_subject(&subject(), uuid(TENANT)),
        MockCapabilities::new().with(&subject(), parse_claim(Scope::BillingRead.wire())),
        NoVerifier,
        MockApiKeyVerifier::new().with_key(&raw, verified_key()),
    );

    let from_header = block_on(registry.authenticate_header(&format!("Bearer {}", key.expose())))
        .expect("a usable header");
    let from_credential = block_on(registry.authenticate(&key)).expect("the same credential");

    assert_eq!(from_header, from_credential);
    assert!(from_header.scopes().contains(Scope::BillingRead));
}

#[test]
fn test_an_unconfigured_provider_is_an_outage_for_a_verified_api_key() {
    let raw = format!("{TENANT_API_KEY_PREFIX}{BODY}");
    let registry = Registry::with_api_keys(
        Plane::Tenant,
        MockRunners::new(),
        MockAccounts::new().with_subject(&subject(), uuid(TENANT)),
        NoCapabilitySource,
        NoVerifier,
        MockApiKeyVerifier::new().with_key(&raw, verified_key()),
    );

    let refused =
        block_on(registry.authenticate(&present(&raw))).expect_err("no capability source");

    assert_eq!(refused, Error::Unavailable);
    assert!(!refused.is_rejection());
}

#[test]
fn test_a_digest_renders_as_the_hex_a_credential_column_stores() {
    let digest = Digest::of(&present(&format!("{RUNNER_TOKEN_PREFIX}{BODY}")));

    assert_eq!(digest.to_string(), digest.as_str());
    assert_eq!(digest.as_str().len(), DIGEST_HEX_LEN);
    assert!(
        digest
            .as_str()
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
    );
    assert_ne!(digest, Digest::of(&present(BODY)));
}

// ── Browser session tokens & CLI OAuth id_tokens ─────────────────────────

#[test]
fn test_a_session_token_reads_its_capabilities_off_the_token() {
    let capabilities = MockCapabilities::new();
    let registry = Registry::new(
        Plane::Tenant,
        MockRunners::new(),
        MockAccounts::new(),
        capabilities.clone(),
        MockVerifier::accepting(VerifiedClaims {
            subject: subject(),
            tenant: Some(uuid(TENANT)),
            workspace_scope: Some(uuid(WORKSPACE)),
            scope_claim: Some("fleet:admin".into()),
            issued_for: TokenUse::BrowserSession,
            profile: None,
        }),
    );

    let principal = block_on(registry.authenticate(&present("eyJhbGciOiJSUzI1NiJ9.e30.sig")))
        .expect("a verified token");

    let person = principal.person().expect("a person");
    assert!(matches!(
        person.credential(),
        PersonCredential::SessionToken { .. }
    ));
    assert_eq!(person.workspace_scope().map(Uuid7::as_str), Some(WORKSPACE));
    assert!(principal.scopes().contains(Scope::FleetRead));
    assert_eq!(capabilities.resolves(), 0, "the claim rides the credential");
}

#[test]
fn test_a_cli_oauth_id_token_resolves_tenant_and_live_scopes() {
    let capabilities =
        MockCapabilities::new().with(&subject(), parse_claim(Scope::FleetWrite.wire()));
    let accounts = MockAccounts::new().with_subject(&subject(), uuid(TENANT));
    let registry = Registry::new(
        Plane::Tenant,
        MockRunners::new(),
        accounts,
        capabilities.clone(),
        MockVerifier::accepting(VerifiedClaims {
            subject: subject(),
            tenant: None,
            workspace_scope: None,
            scope_claim: None,
            issued_for: TokenUse::CliIdentity,
            profile: None,
        }),
    );

    let principal = block_on(registry.authenticate(&present("eyJhbGciOiJSUzI1NiJ9.e30.sig")))
        .expect("CLI OAuth id_token authenticates directly");

    let person = principal.person().expect("a person");
    assert_eq!(*person.credential(), PersonCredential::CliSession);
    assert_eq!(person.tenant().as_str(), TENANT);
    assert!(principal.scopes().contains(Scope::FleetRead));
    assert_eq!(capabilities.resolves(), 1);
}

#[test]
fn test_a_cli_oauth_id_token_for_an_unprovisioned_user_fails_closed() {
    let registry = Registry::new(
        Plane::Tenant,
        MockRunners::new(),
        MockAccounts::new(),
        MockCapabilities::new(),
        MockVerifier::accepting(VerifiedClaims {
            subject: subject(),
            tenant: None,
            workspace_scope: None,
            scope_claim: None,
            issued_for: TokenUse::CliIdentity,
            profile: None,
        }),
    );

    let refused = block_on(registry.authenticate(&present("eyJhbGciOiJSUzI1NiJ9.e30.sig")))
        .expect_err("unprovisioned CLI user must not authenticate");
    assert_eq!(refused, Error::InvalidOrMissingToken);
}

/// An app's token names the person, and both the person's live scopes and what
/// they granted bound what it may do.
#[test]
fn an_mcp_grant_resolves_the_person_and_narrows_what_they_hold() {
    let capabilities =
        MockCapabilities::new().with(&subject(), parse_claim("fleet:admin billing:read"));
    let registry = Registry::new(
        Plane::Mcp,
        MockRunners::new(),
        MockAccounts::new().with_subject(&subject(), uuid(TENANT)),
        capabilities.clone(),
        MockVerifier::accepting(VerifiedClaims {
            subject: subject(),
            tenant: None,
            workspace_scope: None,
            scope_claim: Some("openid fleet:read billing:read".into()),
            issued_for: TokenUse::McpGrant,
            profile: None,
        }),
    );

    let principal = block_on(registry.authenticate(&present("eyJhbGciOiJSUzI1NiJ9.e30.sig")))
        .expect("a token issued for this server");

    let person = principal.person().expect("a person");
    assert_eq!(person.tenant().as_str(), TENANT);
    assert_eq!(person.grant(), Some(parse_claim("fleet:read")));
    assert_eq!(principal.scopes(), parse_claim("fleet:read"));
    assert_eq!(person.workspace_scope(), None);
    assert_eq!(capabilities.resolves(), 1, "the person's scopes are live");
}

#[test]
fn test_expiry_is_the_only_token_failure_a_caller_is_told_about() {
    for (reason, expected) in [
        (VerifyError::Expired, Error::TokenExpired),
        (VerifyError::SignatureInvalid, Error::InvalidOrMissingToken),
        (VerifyError::IssuerMismatch, Error::InvalidOrMissingToken),
        (VerifyError::AudienceMismatch, Error::InvalidOrMissingToken),
        (VerifyError::Malformed, Error::InvalidOrMissingToken),
        (
            VerifyError::UnsupportedAlgorithm,
            Error::InvalidOrMissingToken,
        ),
        (VerifyError::MissingKeyId, Error::InvalidOrMissingToken),
        (VerifyError::KeyNotFound, Error::InvalidOrMissingToken),
        (VerifyError::MissingClaim, Error::InvalidOrMissingToken),
        (VerifyError::KeySetUnavailable, Error::Unavailable),
    ] {
        let registry = Registry::new(
            Plane::Tenant,
            MockRunners::new(),
            MockAccounts::new(),
            NoCapabilitySource,
            MockVerifier::refusing(reason),
        );
        let refused = block_on(registry.authenticate(&present("eyJhbGciOiJSUzI1NiJ9.e30.sig")))
            .expect_err("the verifier refused");
        assert_eq!(refused, expected, "{reason:?}");
    }
}

#[test]
fn test_a_token_without_a_tenant_claim_does_not_authenticate() {
    let registry = Registry::new(
        Plane::Tenant,
        MockRunners::new(),
        MockAccounts::new(),
        NoCapabilitySource,
        MockVerifier::accepting(VerifiedClaims {
            subject: subject(),
            tenant: None,
            workspace_scope: None,
            scope_claim: None,
            issued_for: TokenUse::BrowserSession,
            profile: None,
        }),
    );

    let refused = block_on(registry.authenticate(&present("eyJhbGciOiJSUzI1NiJ9.e30.sig")))
        .expect_err("a person with no tenant is not a principal this daemon can build");

    assert_eq!(refused, Error::InvalidOrMissingToken);
}

#[test]
fn test_an_unmatched_runner_token_is_indistinguishable_from_a_malformed_one() {
    let registry = Registry::new(
        Plane::Runner,
        MockRunners::new(),
        MockAccounts::new(),
        NoCapabilitySource,
        NoVerifier,
    );
    let unmatched =
        block_on(registry.authenticate(&present(&format!("{RUNNER_TOKEN_PREFIX}{BODY}"))))
            .expect_err("no row matches");
    let malformed =
        block_on(registry.authenticate(&present(&format!("{RUNNER_TOKEN_PREFIX}short"))))
            .expect_err("wrong shape");

    assert_eq!(unmatched, malformed);
    assert_eq!(unmatched.detail(), malformed.detail());
}
