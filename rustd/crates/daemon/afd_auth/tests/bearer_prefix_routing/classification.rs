//! Which class a presented value routes to, which plane admits it, and what a
//! deployment with no identity provider still resolves.

use af_wire::paths::RUNNER_TOKEN_PREFIX;
use afd_auth::authenticate::Registry;
use afd_auth::capability::NoCapabilitySource;
use afd_auth::credential::{CredentialKind, TENANT_API_KEY_PREFIX};
use afd_auth::error::Error;
use afd_auth::mock::{MockAccounts, MockApiKeyVerifier, MockCapabilities, MockRunners};
use afd_auth::plane::Plane;
use afd_auth::principal::PersonCredential;
use afd_auth::scope::{Scope, parse_claim};
use afd_auth::verifier::NoVerifier;

use super::{BODY, TENANT, block_on, present, subject, uuid, verified_key};

// ── Classification ───────────────────────────────────────────────────────

#[test]
fn test_each_marker_routes_to_exactly_its_own_class() {
    for (marker, expected) in [
        (TENANT_API_KEY_PREFIX, CredentialKind::TenantApiKey),
        (RUNNER_TOKEN_PREFIX, CredentialKind::RunnerToken),
    ] {
        let presented = present(&format!("{marker}{BODY}"));
        assert_eq!(
            CredentialKind::of(&presented),
            expected,
            "{marker} must route to {expected:?}"
        );
    }
}

#[test]
fn test_an_unmarked_value_is_the_session_token_class() {
    assert_eq!(
        CredentialKind::of(&present("eyJhbGciOiJSUzI1NiJ9.e30.sig")),
        CredentialKind::OidcSessionToken
    );
    assert_eq!(
        CredentialKind::of(&present("agt_something")),
        CredentialKind::OidcSessionToken
    );
}

#[test]
fn test_the_prefix_table_and_the_catalogue_agree() {
    let markered: Vec<_> = CredentialKind::ALL
        .into_iter()
        .filter_map(|kind| kind.prefix().map(|marker| (marker, kind)))
        .collect();
    assert_eq!(markered.len(), 2, "exactly one class carries no marker");
    for (marker, kind) in markered {
        assert_eq!(
            CredentialKind::of(&present(&format!("{marker}{BODY}"))),
            kind
        );
    }
}

// ── The plane boundary ───────────────────────────────────────────────────

/// Every credential kind against every plane, each cell stated.
///
/// A signed token is considered on two planes, and its audience decides between
/// them; `an_audience_admits_a_token_on_one_plane_only` in `afd_identity` holds
/// that half.
#[test]
fn the_plane_table_is_exact() {
    use CredentialKind::{OidcSessionToken, RunnerToken, TenantApiKey};
    let table = [
        (Plane::Tenant, OidcSessionToken, true),
        (Plane::Tenant, TenantApiKey, true),
        (Plane::Tenant, RunnerToken, false),
        (Plane::Runner, OidcSessionToken, false),
        (Plane::Runner, TenantApiKey, false),
        (Plane::Runner, RunnerToken, true),
        (Plane::Mcp, OidcSessionToken, true),
        (Plane::Mcp, TenantApiKey, false),
        (Plane::Mcp, RunnerToken, false),
    ];
    for (plane, kind, admitted) in table {
        assert_eq!(plane.admits(kind), admitted, "{kind:?} on {plane:?}");
    }
    assert_eq!(
        table.len(),
        Plane::ALL.len() * CredentialKind::ALL.len(),
        "a new plane or kind needs its cells stated here"
    );
}

/// An API key or a runner token at the MCP server costs no lookup, and is
/// refused as a missing token would be.
#[test]
fn the_mcp_plane_refuses_every_other_class_without_a_lookup() {
    let runners = MockRunners::new();
    let accounts = MockAccounts::new();
    let registry = Registry::new(
        Plane::Mcp,
        runners.clone(),
        accounts.clone(),
        NoCapabilitySource,
        NoVerifier,
    );
    for marker in [TENANT_API_KEY_PREFIX, RUNNER_TOKEN_PREFIX] {
        let refused = block_on(registry.authenticate(&present(&format!("{marker}{BODY}"))))
            .expect_err("only a signed token is considered here");
        assert_eq!(refused, Error::InvalidOrMissingToken, "{marker}");
    }
    assert_eq!(runners.lookups(), 0);
    assert_eq!(accounts.lookups(), 0);
}

#[test]
fn test_the_runner_plane_refuses_a_tenant_credential_without_a_lookup() {
    let runners = MockRunners::new();
    let accounts = MockAccounts::new();
    let registry = Registry::new(
        Plane::Runner,
        runners.clone(),
        accounts.clone(),
        NoCapabilitySource,
        NoVerifier,
    );

    let refused =
        block_on(registry.authenticate(&present(&format!("{TENANT_API_KEY_PREFIX}{BODY}"))))
            .expect_err("a tenant key must not authenticate on the runner plane");

    assert_eq!(refused, Error::InvalidRunnerToken);
    assert_eq!(refused.code().as_str(), "UZ-RUN-001");
    assert_eq!(runners.lookups(), 0, "the refusal must cost no round trip");
    assert_eq!(accounts.lookups(), 0);
}

#[test]
fn test_the_tenant_plane_refuses_a_runner_token_without_a_lookup() {
    let runners = MockRunners::new();
    let accounts = MockAccounts::new();
    let registry = Registry::new(
        Plane::Tenant,
        runners.clone(),
        accounts.clone(),
        NoCapabilitySource,
        NoVerifier,
    );

    let refused =
        block_on(registry.authenticate(&present(&format!("{RUNNER_TOKEN_PREFIX}{BODY}"))))
            .expect_err("a runner token must not authenticate on the tenant plane");

    assert_eq!(refused, Error::InvalidOrMissingToken);
    assert_eq!(refused.code().as_str(), "UZ-AUTH-002");
    assert_eq!(runners.lookups(), 0);
    assert_eq!(accounts.lookups(), 0);
}

// ── Provider API keys & unconfigured deployments ─────────────────────────

#[test]
fn test_an_api_key_resolves_without_a_jwt_verifier() {
    let raw = format!("{TENANT_API_KEY_PREFIX}{BODY}");
    let tenant_key = present(&raw);
    let accounts = MockAccounts::new().with_subject(&subject(), uuid(TENANT));
    let capabilities =
        MockCapabilities::new().with(&subject(), parse_claim(Scope::FleetWrite.wire()));
    let api_keys = MockApiKeyVerifier::new().with_key(&raw, verified_key());
    let registry = Registry::with_api_keys(
        Plane::Tenant,
        MockRunners::new(),
        accounts,
        capabilities,
        NoVerifier,
        api_keys,
    );

    let principal =
        block_on(registry.authenticate(&tenant_key)).expect("api key authenticates via provider");
    let person = principal.person().expect("a person");
    assert_eq!(*person.credential(), PersonCredential::TenantApiKey);
    assert!(principal.scopes().contains(Scope::FleetRead));
}

#[test]
fn test_a_deployment_with_no_identity_provider_refuses_tokens_and_api_keys() {
    let registry = Registry::new(
        Plane::Tenant,
        MockRunners::new(),
        MockAccounts::new(),
        NoCapabilitySource,
        NoVerifier,
    );

    for raw in [
        "eyJhbGciOiJSUzI1NiJ9.e30.sig".to_owned(),
        format!("{TENANT_API_KEY_PREFIX}{BODY}"),
    ] {
        let refused =
            block_on(registry.authenticate(&present(&raw))).expect_err("no verifier configured");
        assert_eq!(refused, Error::InvalidOrMissingToken);
        assert!(refused.is_rejection(), "not an outage: nothing is down");
    }
}
