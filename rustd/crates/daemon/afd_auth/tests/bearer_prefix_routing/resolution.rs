//! Runner token resolution, provider API-key resolution, and outages that are
//! never mistaken for rejections.

use af_wire::paths::RUNNER_TOKEN_PREFIX;
use afd_auth::api_key::ApiKeyVerifyError;
use afd_auth::authenticate::Registry;
use afd_auth::capability::NoCapabilitySource;
use afd_auth::credential::TENANT_API_KEY_PREFIX;
use afd_auth::error::Error;
use afd_auth::mock::{MockAccounts, MockApiKeyVerifier, MockCapabilities, MockRunners};
use afd_auth::plane::Plane;
use afd_auth::runner::{Liveness, RunnerRecord};
use afd_auth::scope::{Scope, ScopeSet};
use afd_auth::verifier::NoVerifier;

use super::{BODY, RUNNER, TENANT, block_on, live_machine, present, subject, uuid, verified_key};

// ── Shape checks & revocations ───────────────────────────────────────────

#[test]
fn test_a_malformed_runner_token_costs_no_round_trip() {
    let runners = MockRunners::new();
    let registry = Registry::new(
        Plane::Runner,
        runners.clone(),
        MockAccounts::new(),
        NoCapabilitySource,
        NoVerifier,
    );
    for body in ["", "tooshort", &BODY.to_uppercase(), &format!("{BODY}0")] {
        let refused =
            block_on(registry.authenticate(&present(&format!("{RUNNER_TOKEN_PREFIX}{body}"))))
                .expect_err("a malformed runner body proves nothing");
        assert_eq!(refused, Error::InvalidRunnerToken, "{body}");
    }
    assert_eq!(
        runners.lookups(),
        0,
        "a shape refusal must not reach the datastore"
    );
}

#[test]
fn test_a_bare_api_key_prefix_costs_no_provider_call() {
    let api_keys = MockApiKeyVerifier::new();
    let registry = Registry::with_api_keys(
        Plane::Tenant,
        MockRunners::new(),
        MockAccounts::new(),
        NoCapabilitySource,
        NoVerifier,
        api_keys.clone(),
    );
    let refused = block_on(registry.authenticate(&present(TENANT_API_KEY_PREFIX)))
        .expect_err("bare prefix has no secret body");
    assert_eq!(refused, Error::InvalidOrMissingToken);
    assert_eq!(api_keys.verifications(), 0);
}

#[test]
fn test_each_class_answers_its_own_revocation_and_expiry_codes() {
    let raw_key = format!("{TENANT_API_KEY_PREFIX}{BODY}");
    for (err, expected, code) in [
        (
            ApiKeyVerifyError::Revoked,
            Error::TenantKeyRevoked,
            "UZ-APIKEY-004",
        ),
        (
            ApiKeyVerifyError::Expired,
            Error::TokenExpired,
            "UZ-AUTH-003",
        ),
        (
            ApiKeyVerifyError::Invalid,
            Error::InvalidOrMissingToken,
            "UZ-AUTH-002",
        ),
        (
            ApiKeyVerifyError::Unavailable,
            Error::Unavailable,
            "UZ-AUTH-004",
        ),
    ] {
        let registry = Registry::with_api_keys(
            Plane::Tenant,
            MockRunners::new(),
            MockAccounts::new(),
            MockCapabilities::new(),
            NoVerifier,
            MockApiKeyVerifier::new().with_error(&raw_key, err),
        );
        let refused = block_on(registry.authenticate(&present(&raw_key))).expect_err("must refuse");
        assert_eq!(refused, expected, "{err:?}");
        assert_eq!(refused.code().as_str(), code, "{err:?}");
    }

    let token = present(&format!("{RUNNER_TOKEN_PREFIX}{BODY}"));
    let registry = Registry::new(
        Plane::Runner,
        MockRunners::new().with_runner(
            &token,
            RunnerRecord {
                runner: uuid(RUNNER),
                degraded: false,
                live: Liveness::Revoked,
            },
        ),
        MockAccounts::new(),
        NoCapabilitySource,
        NoVerifier,
    );
    let refused = block_on(registry.authenticate(&token)).expect_err("a revoked runner");
    assert_eq!(refused, Error::RunnerStateBlocked);
    assert_eq!(refused.code().as_str(), "UZ-RUN-009");

    let registry = Registry::new(
        Plane::Runner,
        MockRunners::new().with_runner(
            &token,
            RunnerRecord {
                runner: uuid(RUNNER),
                degraded: false,
                live: Liveness::Paused,
            },
        ),
        MockAccounts::new(),
        NoCapabilitySource,
        NoVerifier,
    );
    let refused = block_on(registry.authenticate(&token)).expect_err("a cordoned runner");
    assert_eq!(refused, Error::RunnerPaused);
    assert_eq!(refused.code().as_str(), "UZ-RUN-035");
    assert!(!refused.is_rejection());
}

#[test]
fn test_an_api_key_for_an_unprovisioned_user_fails_closed() {
    let raw = format!("{TENANT_API_KEY_PREFIX}{BODY}");
    let registry = Registry::with_api_keys(
        Plane::Tenant,
        MockRunners::new(),
        MockAccounts::new(),
        MockCapabilities::new(),
        NoVerifier,
        MockApiKeyVerifier::new().with_key(&raw, verified_key()),
    );
    let refused =
        block_on(registry.authenticate(&present(&raw))).expect_err("deleted/unprovisioned user");
    assert_eq!(refused, Error::InvalidOrMissingToken);
}

#[test]
fn test_a_runner_token_yields_a_machine_principal_carrying_its_verdict() {
    for degraded in [false, true] {
        let token = present(&format!("{RUNNER_TOKEN_PREFIX}{BODY}"));
        let capabilities = MockCapabilities::new();
        let registry = Registry::new(
            Plane::Runner,
            MockRunners::new().with_runner(&token, live_machine(degraded)),
            MockAccounts::new(),
            capabilities.clone(),
            NoVerifier,
        );

        let principal = block_on(registry.authenticate(&token)).expect("an active runner");
        let runner = principal.runner().expect("a machine principal");
        assert_eq!(runner.id().as_str(), RUNNER);
        assert_eq!(runner.is_degraded(), degraded);
        assert!(principal.tenant().is_none(), "a runner holds no tenant");
        assert_eq!(
            principal.scopes(),
            ScopeSet::from_scopes(&[Scope::RunnerSelf])
        );
        assert_eq!(capabilities.resolves(), 0);
    }
}

// ── Outage, which is never a rejection ───────────────────────────────────

#[test]
fn test_a_datastore_outage_is_never_an_authentication_rejection() {
    let token = present(&format!("{RUNNER_TOKEN_PREFIX}{BODY}"));
    let runners = MockRunners::new().with_runner(&token, live_machine(false));
    runners.set_unavailable(true);
    let registry = Registry::new(
        Plane::Runner,
        runners,
        MockAccounts::new(),
        NoCapabilitySource,
        NoVerifier,
    );

    let refused = block_on(registry.authenticate(&token)).expect_err("the datastore is down");

    assert_eq!(refused, Error::Unavailable);
    assert_eq!(refused.code().as_str(), "UZ-AUTH-004");
    assert!(!refused.is_rejection());
}

#[test]
fn test_a_provider_outage_is_an_outage_and_not_an_empty_capability_set() {
    let raw = format!("{TENANT_API_KEY_PREFIX}{BODY}");
    let capabilities = MockCapabilities::new();
    capabilities.set_unavailable(true);
    let registry = Registry::with_api_keys(
        Plane::Tenant,
        MockRunners::new(),
        MockAccounts::new().with_subject(&subject(), uuid(TENANT)),
        capabilities,
        NoVerifier,
        MockApiKeyVerifier::new().with_key(&raw, verified_key()),
    );

    let refused = block_on(registry.authenticate(&present(&raw))).expect_err("provider is down");

    assert_eq!(refused, Error::Unavailable);
    assert!(!refused.is_rejection());
}

#[test]
fn test_a_subject_the_provider_forgot_authenticates_to_nothing() {
    let raw = format!("{TENANT_API_KEY_PREFIX}{BODY}");
    let registry = Registry::with_api_keys(
        Plane::Tenant,
        MockRunners::new(),
        MockAccounts::new().with_subject(&subject(), uuid(TENANT)),
        MockCapabilities::new(),
        NoVerifier,
        MockApiKeyVerifier::new().with_key(&raw, verified_key()),
    );

    let principal =
        block_on(registry.authenticate(&present(&raw))).expect("the key itself proved fine");

    assert!(principal.scopes().is_empty(), "fail closed, by absence");
    let _denied = afd_auth::require_scope(&principal, &[Scope::FleetRead])
        .expect_err("zero-scope principal must fail scope gate");
}

#[test]
fn test_a_subject_directory_outage_is_never_an_authentication_rejection() {
    let raw = format!("{TENANT_API_KEY_PREFIX}{BODY}");
    let accounts = MockAccounts::new().with_subject(&subject(), uuid(TENANT));
    accounts.set_unavailable(true);
    let registry = Registry::with_api_keys(
        Plane::Tenant,
        MockRunners::new(),
        accounts,
        MockCapabilities::new(),
        NoVerifier,
        MockApiKeyVerifier::new().with_key(&raw, verified_key()),
    );
    let refused = block_on(registry.authenticate(&present(&raw))).expect_err("accounts is down");
    assert_eq!(refused, Error::Unavailable);
    assert!(!refused.is_rejection());
}

#[test]
fn test_an_api_key_verifier_outage_is_never_an_authentication_rejection() {
    let raw = format!("{TENANT_API_KEY_PREFIX}{BODY}");
    let api_keys = MockApiKeyVerifier::new().with_key(&raw, verified_key());
    api_keys.set_unavailable(true);
    let registry = Registry::with_api_keys(
        Plane::Tenant,
        MockRunners::new(),
        MockAccounts::new().with_subject(&subject(), uuid(TENANT)),
        MockCapabilities::new(),
        NoVerifier,
        api_keys,
    );
    let refused = block_on(registry.authenticate(&present(&raw))).expect_err("verifier is down");
    assert_eq!(refused, Error::Unavailable);
    assert!(!refused.is_rejection());
}
