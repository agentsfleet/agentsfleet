#![expect(
    clippy::expect_used,
    reason = "validated identity values are test fixture preconditions"
)]

use std::time::Duration;

use afd_api_ingress::services::SignupMetadata as _;
use afd_api_tenant::services::TenantKeys as _;
use afd_auth::api_key::{ApiKeyVerifier as _, ApiKeyVerifyError, NoApiKeyVerifier};
use afd_auth::capability::{CapabilitySource as _, NoCapabilitySource};
use afd_auth::credential::Presented;
use afd_auth::plane::Plane;
use afd_auth::principal::Subject;
use afd_auth::verifier::{NoVerifier, TokenVerifier as _, VerifyError};
use afd_identity::{
    ApiKeyStoreError, ClaimUnavailable, ClerkApiKeys, MetadataUnwritten, ProviderClaims,
    ProviderMetadata, ProviderSecret,
};
use afd_tenant::apikey::{ApiKeySort, Deactivation, KeyId, KeyName, MintRequest};

use super::backend::build_key_set;
use super::clerk::{build_api_keys, build_claims, build_metadata, resolve, resolve_with};
use super::{
    ApiKeysBackend, Capabilities, NoWriteback, PROVIDER_TIMEOUT, Sessions, SignupWriteback, Timing,
};
use crate::preflight::{ClerkBackendConfig, IdentityConfig, IdentityProvider};

fn configured() -> IdentityConfig {
    IdentityConfig {
        provider: IdentityProvider::Clerk,
        issuer: "https://identity.example.test".into(),
        audience: "agentsfleet".into(),
        client_id: None,
        mcp: None,
        jwks_url: None,
        clerk: Some(ClerkBackendConfig {
            api_base: "https://api.example.test".into(),
            secret: ProviderSecret::new("fixture-secret").expect("fixture secret is valid"),
        }),
        transport: afd_identity::Transport::Direct,
    }
}

#[test]
fn complete_configuration_constructs_all_identity_seams() {
    let resolved = resolve(&configured(), Timing::default());
    assert!(matches!(resolved.capabilities, Capabilities::Clerk(_)));
    assert!(matches!(resolved.sessions, Sessions::Jwks(_)));
    assert!(matches!(
        resolved.signup_writeback,
        SignupWriteback::Provider(_)
    ));
    assert!(matches!(resolved.api_keys, ApiKeysBackend::Clerk(_)));
}

fn claims(identity: &IdentityConfig) -> Result<ProviderClaims, ClaimUnavailable> {
    build_claims(identity, PROVIDER_TIMEOUT)
}

fn metadata(identity: &IdentityConfig) -> Result<ProviderMetadata, MetadataUnwritten> {
    build_metadata(identity, PROVIDER_TIMEOUT)
}

fn api_keys(identity: &IdentityConfig) -> Result<ClerkApiKeys, ApiKeyStoreError> {
    build_api_keys(identity, PROVIDER_TIMEOUT)
}

#[test]
fn the_configured_key_set_timeout_reaches_its_client() {
    let timing = Timing {
        key_set_timeout: Duration::from_secs(2),
        ..Timing::default()
    };
    let mut seen = None;
    let resolved = resolve_with(
        &configured(),
        timing,
        claims,
        |identity, url, timeout| {
            seen = Some(timeout);
            build_key_set(identity, url, timeout)
        },
        metadata,
        api_keys,
    );
    assert!(matches!(resolved.sessions, Sessions::Jwks(_)));
    assert_eq!(seen, Some(Duration::from_secs(2)));
}

#[test]
fn each_unbuildable_client_degrades_only_its_own_seam() {
    let identity = configured();
    let r = resolve_with(
        &identity,
        Timing::default(),
        |_identity| Err(ClaimUnavailable::Unreachable),
        build_key_set,
        metadata,
        api_keys,
    );
    assert!(matches!(r.capabilities, Capabilities::Unconfigured(_)));
    assert!(matches!(r.sessions, Sessions::Jwks(_)));
    assert!(matches!(r.signup_writeback, SignupWriteback::Provider(_)));
    assert!(matches!(r.api_keys, ApiKeysBackend::Clerk(_)));

    let r = resolve_with(
        &identity,
        Timing::default(),
        claims,
        |_identity, _url, _timeout| Err(VerifyError::KeySetUnavailable),
        metadata,
        api_keys,
    );
    assert!(matches!(r.capabilities, Capabilities::Clerk(_)));
    assert!(matches!(r.sessions, Sessions::Unconfigured(_)));
    assert!(matches!(r.signup_writeback, SignupWriteback::Provider(_)));

    let r = resolve_with(
        &identity,
        Timing::default(),
        claims,
        build_key_set,
        |_identity| Err(MetadataUnwritten::Unreachable),
        api_keys,
    );
    assert!(matches!(
        r.signup_writeback,
        SignupWriteback::Unconfigured(_)
    ));
    assert!(matches!(r.api_keys, ApiKeysBackend::Clerk(_)));

    let r = resolve_with(
        &identity,
        Timing::default(),
        claims,
        build_key_set,
        metadata,
        |_identity| Err(ApiKeyStoreError::Unavailable),
    );
    assert!(matches!(r.api_keys, ApiKeysBackend::Unconfigured(_)));
    assert!(matches!(r.capabilities, Capabilities::Clerk(_)));
}

#[tokio::test]
async fn unconfigured_dispatch_fails_closed() {
    let subject = Subject::new("user_fixture").expect("fixture subject is valid");
    let capabilities = Capabilities::Unconfigured(NoCapabilitySource);
    let _cap_err = capabilities
        .capabilities(&subject)
        .await
        .expect_err("unconfigured capability source fails closed");
    capabilities.evict(&subject).await;

    let presented = Presented::new("session.fixture.token").expect("fixture token");
    assert_eq!(
        Sessions::Unconfigured(NoVerifier)
            .verify(Plane::Tenant, &presented)
            .await,
        Err(VerifyError::NotConfigured)
    );

    let keys = ApiKeysBackend::Unconfigured(NoApiKeyVerifier);
    let key = Presented::new("ak_fixture_key").expect("key");
    assert_eq!(
        keys.verify_api_key(&key).await,
        Err(ApiKeyVerifyError::NotConfigured)
    );
    keys.evict_subject(&subject);
    let name = KeyName::parse("ci").expect("name");
    let now = af_core::clock::now();
    let _mint_err = keys
        .mint(
            &MintRequest {
                subject: &subject,
                name,
            },
            now,
        )
        .await
        .expect_err("unconfigured mint fails closed");
    let page = af_core::paging::Page::<ApiKeySort> {
        limit: 10,
        sort: ApiKeySort::CreatedDescending,
        cursor: None,
    };
    let _list_err = keys
        .list(&subject, &page)
        .await
        .expect_err("unconfigured list fails closed");
    let key_id = KeyId::parse("ak_1").expect("id");
    let _revoke_err = keys
        .revoke(&subject, key_id, Deactivation::parse(false).expect("d"))
        .await
        .expect_err("unconfigured revoke fails closed");
    let _delete_err = keys
        .delete(&subject, key_id)
        .await
        .expect_err("unconfigured delete fails closed");
}

#[tokio::test]
async fn configured_session_dispatch_still_refuses_malformed_tokens_locally() {
    let resolved = resolve(&configured(), Timing::default());
    let presented = Presented::new("not-a-jwt").expect("fixture token is nonblank");
    assert_eq!(
        resolved.sessions.verify(Plane::Tenant, &presented).await,
        Err(VerifyError::Malformed)
    );
}

#[tokio::test]
async fn a_writeback_with_no_client_refuses_rather_than_reporting_success() {
    let subject = Subject::new("user_fixture").expect("fixture subject is valid");
    let writeback = SignupWriteback::Unconfigured(NoWriteback);
    assert_eq!(
        writeback
            .write_signup(&subject, "tn_fixture", "fleet:admin")
            .await,
        Err(MetadataUnwritten::Unreachable)
    );
}

#[tokio::test]
async fn a_configured_writeback_reports_the_outage_instead_of_swallowing_it() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let api_base = format!("http://{}", listener.local_addr().expect("a bound address"));
    drop(listener);

    let identity = IdentityConfig {
        clerk: Some(ClerkBackendConfig {
            api_base: api_base.into(),
            secret: ProviderSecret::new("fixture-secret").expect("fixture secret is valid"),
        }),
        ..configured()
    };
    let resolved = resolve(&identity, Timing::default());
    assert!(matches!(
        resolved.signup_writeback,
        SignupWriteback::Provider(_)
    ));

    let subject = Subject::new("user_fixture").expect("fixture subject is valid");
    assert_eq!(
        resolved
            .signup_writeback
            .write_signup(&subject, "tn_fixture", "fleet:admin")
            .await,
        Err(MetadataUnwritten::Unreachable),
    );
}

#[test]
fn an_issuer_that_derives_no_key_set_url_leaves_only_the_session_seam_unconfigured() {
    let identity = IdentityConfig {
        issuer: "/".into(),
        ..configured()
    };
    let resolved = resolve(&identity, Timing::default());
    assert!(matches!(resolved.sessions, Sessions::Unconfigured(_)));
    assert!(matches!(resolved.capabilities, Capabilities::Clerk(_)));
    assert!(matches!(
        resolved.signup_writeback,
        SignupWriteback::Provider(_)
    ));
    assert!(matches!(resolved.api_keys, ApiKeysBackend::Clerk(_)));
}

#[tokio::test]
async fn rauthy_boot_fails_fast_when_discovery_or_jwks_is_unreachable() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let dead_issuer = format!(
        "http://{}/auth/v1",
        listener.local_addr().expect("bound addr")
    );
    drop(listener);

    let identity = IdentityConfig {
        provider: IdentityProvider::Rauthy,
        issuer: dead_issuer.into(),
        audience: "agentsfleet".into(),
        client_id: Some("agentsfleet-cli".into()),
        mcp: None,
        jwks_url: None,
        clerk: None,
        transport: afd_identity::Transport::Direct,
    };
    let db = afd_db::test_util::unreachable_db();
    let err = super::resolve_for_boot(
        &identity,
        Timing::default(),
        &db,
        af_crypto::entropy::Entropy::new(),
    )
    .await
    .expect_err("Rauthy mode refuses boot when provider is unreachable");
    assert!(matches!(
        err,
        crate::error::BootFailure::Identity(VerifyError::KeySetUnavailable)
    ));
}
