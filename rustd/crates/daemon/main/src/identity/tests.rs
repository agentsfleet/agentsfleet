#![expect(
    clippy::expect_used,
    reason = "validated identity values are test fixture preconditions"
)]

use std::time::Duration;

use afd_api_ingress::services::SignupMetadata as _;
use afd_api_tenant::services::TenantKeys as _;
use afd_auth::account::{AccountResolver as _, SubjectContext};
use afd_auth::api_key::{ApiKeyVerifier as _, ApiKeyVerifyError};
use afd_auth::capability::CapabilitySource as _;
use afd_auth::credential::Presented;
use afd_auth::plane::Plane;
use afd_auth::principal::Subject;
use afd_auth::verifier::{TokenVerifier as _, VerifyError};
use afd_identity::{
    ApiKeyStoreError, ClaimUnavailable, ClerkApiKeys, MetadataUnwritten, ProviderClaims,
    ProviderMetadata, ProviderSecret,
};
use afd_tenant::apikey::{ApiKeySort, Deactivation, KeyId, KeyName, MintRequest};

use super::clerk::{Clerk, build_api_keys, build_claims, build_metadata};
use super::oidc::build_key_set;
use super::{Identity, PROVIDER_TIMEOUT, Timing};
use crate::preflight::{ClerkConfig, IdentityConfig, IdentityProvider};

fn clerk_cfg() -> ClerkConfig {
    ClerkConfig {
        api_base: "https://api.example.test".into(),
        secret: ProviderSecret::new("fixture-secret").expect("fixture secret is valid"),
    }
}

fn configured() -> IdentityConfig {
    IdentityConfig {
        provider: IdentityProvider::Clerk(clerk_cfg()),
        issuer: "https://identity.example.test".into(),
        audience: "agentsfleet".into(),
        client_id: None,
        mcp: None,
        jwks_url: None,
        transport: afd_identity::Transport::Direct,
    }
}

fn claims(
    identity: &IdentityConfig,
    clerk: &ClerkConfig,
) -> Result<ProviderClaims, ClaimUnavailable> {
    build_claims(identity, clerk, PROVIDER_TIMEOUT)
}

fn metadata(
    identity: &IdentityConfig,
    clerk: &ClerkConfig,
) -> Result<ProviderMetadata, MetadataUnwritten> {
    build_metadata(identity, clerk, PROVIDER_TIMEOUT)
}

fn api_keys(
    identity: &IdentityConfig,
    clerk: &ClerkConfig,
) -> Result<ClerkApiKeys, ApiKeyStoreError> {
    build_api_keys(identity, clerk, PROVIDER_TIMEOUT)
}

#[tokio::test]
async fn complete_configuration_constructs_all_identity_seams() {
    let db = afd_db::test_util::unreachable_db();
    let clerk = Clerk::new(&configured(), &clerk_cfg(), Timing::default(), &db);
    assert!(clerk.has_capabilities());
    assert!(clerk.has_sessions());
    assert!(clerk.has_writeback());
    assert!(clerk.has_api_keys());
}

#[tokio::test]
async fn the_configured_key_set_timeout_reaches_its_client() {
    let timing = Timing {
        key_set_timeout: Duration::from_secs(2),
        ..Timing::default()
    };
    let mut seen = None;
    let db = afd_db::test_util::unreachable_db();
    let clerk = Clerk::build_with(
        &configured(),
        &clerk_cfg(),
        timing,
        &db,
        claims,
        |identity, url, timeout| {
            seen = Some(timeout);
            build_key_set(identity, url, timeout)
        },
        metadata,
        api_keys,
    );
    assert!(clerk.has_sessions());
    assert_eq!(seen, Some(Duration::from_secs(2)));
}

#[tokio::test]
async fn each_unbuildable_client_degrades_only_its_own_seam() {
    let identity = configured();
    let cfg = clerk_cfg();
    let db = afd_db::test_util::unreachable_db();

    let c = Clerk::build_with(
        &identity,
        &cfg,
        Timing::default(),
        &db,
        |_id, _cfg| Err(ClaimUnavailable::Unreachable),
        build_key_set,
        metadata,
        api_keys,
    );
    assert!(!c.has_capabilities());
    assert!(c.has_sessions());
    assert!(c.has_writeback());
    assert!(c.has_api_keys());

    let c = Clerk::build_with(
        &identity,
        &cfg,
        Timing::default(),
        &db,
        claims,
        |_id, _url, _timeout| Err(VerifyError::KeySetUnavailable),
        metadata,
        api_keys,
    );
    assert!(c.has_capabilities());
    assert!(!c.has_sessions());
    assert!(c.has_writeback());

    let c = Clerk::build_with(
        &identity,
        &cfg,
        Timing::default(),
        &db,
        claims,
        build_key_set,
        |_id, _cfg| Err(MetadataUnwritten::Unreachable),
        api_keys,
    );
    assert!(!c.has_writeback());
    assert!(c.has_api_keys());

    let c = Clerk::build_with(
        &identity,
        &cfg,
        Timing::default(),
        &db,
        claims,
        build_key_set,
        metadata,
        |_id, _cfg| Err(ApiKeyStoreError::Unavailable),
    );
    assert!(!c.has_api_keys());
    assert!(c.has_capabilities());
}

#[tokio::test]
async fn unconfigured_dispatch_fails_closed() {
    let unconfigured = Identity::unconfigured();
    let subject = Subject::new("user_fixture").expect("fixture subject is valid");
    assert_eq!(unconfigured.resolve_subject(&subject).await, Ok(None));
    assert_identity_fails_closed(&unconfigured, Ok(None)).await;

    let db = afd_db::test_util::unreachable_db();
    let degraded = Identity::from_clerk(Clerk::build_with(
        &configured(),
        &clerk_cfg(),
        Timing::default(),
        &db,
        |_id, _cfg| Err(ClaimUnavailable::Unreachable),
        |_id, _url, _timeout| Err(VerifyError::KeySetUnavailable),
        |_id, _cfg| Err(MetadataUnwritten::Unreachable),
        |_id, _cfg| Err(ApiKeyStoreError::Unavailable),
    ));
    assert_identity_fails_closed(&degraded, Err(afd_auth::error::Unavailable)).await;
}

async fn assert_identity_fails_closed(
    identity: &Identity,
    expected_account: Result<Option<af_core::id::Uuid7>, afd_auth::error::Unavailable>,
) {
    let subject = Subject::new("user_fixture").expect("fixture subject is valid");
    assert!(!identity.is_configured());
    let presented = Presented::new("session.fixture.token").expect("fixture token");
    assert_eq!(
        identity
            .resolve_account(SubjectContext::cli(&subject, None, &presented))
            .await,
        expected_account
    );
    let _cap_err = identity
        .capabilities(&subject)
        .await
        .expect_err("unconfigured capability source fails closed");
    identity.evict_subject(&subject).await;

    assert_eq!(
        identity.verify(Plane::Tenant, &presented).await,
        Err(VerifyError::NotConfigured)
    );

    let key = Presented::new("ak_fixture_key").expect("key");
    assert_eq!(
        identity.verify_api_key(&key).await,
        Err(ApiKeyVerifyError::NotConfigured)
    );
    let name = KeyName::parse("ci").expect("name");
    let now = af_core::clock::now();
    let _mint_err = identity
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
    let _list_err = identity
        .list(&subject, &page)
        .await
        .expect_err("unconfigured list fails closed");
    let key_id = KeyId::parse("ak_1").expect("id");
    let _revoke_err = identity
        .revoke(&subject, key_id, Deactivation::parse(false).expect("d"))
        .await
        .expect_err("unconfigured revoke fails closed");
    let _delete_err = identity
        .delete(&subject, key_id)
        .await
        .expect_err("unconfigured delete fails closed");
    assert_eq!(
        identity
            .write_signup(&subject, "tn_fixture", "fleet:admin")
            .await,
        Err(MetadataUnwritten::Unreachable)
    );
}

#[tokio::test]
async fn configured_session_dispatch_still_refuses_malformed_tokens_locally() {
    let db = afd_db::test_util::unreachable_db();
    let identity = Identity::from_clerk(Clerk::new(
        &configured(),
        &clerk_cfg(),
        Timing::default(),
        &db,
    ));
    let presented = Presented::new("not-a-jwt").expect("fixture token is nonblank");
    assert_eq!(
        identity.verify(Plane::Tenant, &presented).await,
        Err(VerifyError::Malformed)
    );
}

#[tokio::test]
async fn a_configured_writeback_reports_the_outage_instead_of_swallowing_it() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let api_base = format!("http://{}", listener.local_addr().expect("a bound address"));
    drop(listener);

    let cfg = ClerkConfig {
        api_base: api_base.into(),
        secret: ProviderSecret::new("fixture-secret").expect("fixture secret is valid"),
    };
    let identity_cfg = IdentityConfig {
        provider: IdentityProvider::Clerk(cfg.clone()),
        ..configured()
    };
    let db = afd_db::test_util::unreachable_db();
    let clerk = Clerk::new(&identity_cfg, &cfg, Timing::default(), &db);
    assert!(clerk.has_writeback());
    let identity = Identity::from_clerk(clerk);

    let subject = Subject::new("user_fixture").expect("fixture subject is valid");
    assert_eq!(
        identity
            .write_signup(&subject, "tn_fixture", "fleet:admin")
            .await,
        Err(MetadataUnwritten::Unreachable),
    );
}

#[tokio::test]
async fn an_issuer_that_derives_no_key_set_url_leaves_only_the_session_seam_unconfigured() {
    let identity = IdentityConfig {
        issuer: "/".into(),
        ..configured()
    };
    let db = afd_db::test_util::unreachable_db();
    let clerk = Clerk::new(&identity, &clerk_cfg(), Timing::default(), &db);
    assert!(!clerk.has_sessions());
    assert!(clerk.has_capabilities());
    assert!(clerk.has_writeback());
    assert!(clerk.has_api_keys());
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
        transport: afd_identity::Transport::Direct,
    };
    let db = afd_db::test_util::unreachable_db();
    let err = Identity::open(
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
    assert_eq!(err.code(), af_core::error_code::AUTH_UNAVAILABLE);
}
