#![expect(
    clippy::expect_used,
    reason = "validated identity values are test fixture preconditions"
)]

use afd_api_ingress::services::SignupMetadata as _;
use afd_auth::capability::{CapabilitySource as _, NoCapabilitySource};
use afd_auth::credential::Presented;
use afd_auth::principal::Subject;
use afd_auth::verifier::{NoVerifier, TokenVerifier as _, VerifyError};
use std::time::Duration;

use afd_identity::{
    ClaimUnavailable, MetadataUnwritten, ProviderClaims, ProviderMetadata, ProviderSecret,
};

use super::{
    Capabilities, NoWriteback, PROVIDER_TIMEOUT, Sessions, SignupWriteback, Timing, build_claims,
    build_key_set, build_metadata, resolve, resolve_with,
};
use crate::preflight::IdentityConfig;

fn configured() -> IdentityConfig {
    IdentityConfig {
        issuer: "https://identity.example.test".into(),
        audience: "agentsfleet".into(),
        client_id: None,
        jwks_url: None,
        api_base: "https://api.example.test".into(),
        secret: ProviderSecret::new("fixture-secret").expect("fixture secret is valid"),
        transport: afd_identity::Transport::Direct,
    }
}

#[test]
fn complete_configuration_constructs_both_identity_seams() {
    let (capabilities, sessions, writeback) = resolve(&configured(), Timing::default());
    assert!(matches!(capabilities, Capabilities::Provider(_)));
    assert!(matches!(sessions, Sessions::Jwks(_)));
    assert!(matches!(writeback, SignupWriteback::Provider(_)));
}

fn claims(identity: &IdentityConfig) -> Result<ProviderClaims, ClaimUnavailable> {
    build_claims(identity, PROVIDER_TIMEOUT)
}

fn metadata(identity: &IdentityConfig) -> Result<ProviderMetadata, MetadataUnwritten> {
    build_metadata(identity, PROVIDER_TIMEOUT)
}

/// The configured key-set timeout, not the default, is what the key-set
/// client is built with.
#[test]
fn the_configured_key_set_timeout_reaches_its_client() {
    let timing = Timing {
        key_set_timeout: Duration::from_secs(2),
        ..Timing::default()
    };
    let mut seen = None;
    let (_capabilities, sessions, _writeback) = resolve_with(
        &configured(),
        timing,
        claims,
        |identity, url, timeout| {
            seen = Some(timeout);
            build_key_set(identity, url, timeout)
        },
        metadata,
    );
    assert!(matches!(sessions, Sessions::Jwks(_)));
    assert_eq!(seen, Some(Duration::from_secs(2)));
}

#[test]
fn each_unbuildable_client_degrades_only_its_own_seam() {
    let identity = configured();
    let (capabilities, sessions, writeback) = resolve_with(
        &identity,
        Timing::default(),
        |_identity| Err(ClaimUnavailable::Unreachable),
        build_key_set,
        metadata,
    );
    assert!(matches!(capabilities, Capabilities::Unconfigured(_)));
    assert!(matches!(sessions, Sessions::Jwks(_)));
    assert!(matches!(writeback, SignupWriteback::Provider(_)));

    let (capabilities, sessions, writeback) = resolve_with(
        &identity,
        Timing::default(),
        claims,
        |_identity, _url, _timeout| Err(VerifyError::KeySetUnavailable),
        metadata,
    );
    assert!(matches!(capabilities, Capabilities::Provider(_)));
    assert!(matches!(sessions, Sessions::Unconfigured(_)));
    assert!(matches!(writeback, SignupWriteback::Provider(_)));

    // The writeback degrades on its own too: a client it cannot build leaves
    // the capability read and the session verifier untouched.
    let (capabilities, sessions, writeback) = resolve_with(
        &identity,
        Timing::default(),
        claims,
        build_key_set,
        |_identity| Err(MetadataUnwritten::Unreachable),
    );
    assert!(matches!(capabilities, Capabilities::Provider(_)));
    assert!(matches!(sessions, Sessions::Jwks(_)));
    assert!(matches!(writeback, SignupWriteback::Unconfigured(_)));
}

#[tokio::test]
async fn unconfigured_dispatch_never_disguises_an_outage_as_empty_authority() {
    let subject = Subject::new("user_fixture").expect("fixture subject is valid");
    let capabilities = Capabilities::Unconfigured(NoCapabilitySource);
    let _unavailable = capabilities
        .capabilities(&subject)
        .await
        .expect_err("an absent capability provider is unavailable");

    let presented = Presented::new("session.fixture.token").expect("fixture token is nonblank");
    let sessions = Sessions::Unconfigured(NoVerifier);
    assert_eq!(
        sessions.verify(&presented).await,
        Err(VerifyError::NotConfigured)
    );
}

#[tokio::test]
async fn configured_session_dispatch_still_refuses_malformed_tokens_locally() {
    let (_capabilities, sessions, _writeback) = resolve(&configured(), Timing::default());
    let presented = Presented::new("not-a-jwt").expect("fixture token is nonblank");
    assert_eq!(
        sessions.verify(&presented).await,
        Err(VerifyError::Malformed)
    );
}

#[tokio::test]
async fn a_writeback_with_no_client_refuses_rather_than_reporting_success() {
    // The dispatch arm and `NoWriteback` together. Answering `Ok` here would be
    // the worst available outcome: signup has already committed the tenant row,
    // so a silent success leaves an account whose next token carries no
    // `tenant_id` and no record that anything failed. The refusal is what puts
    // a line in front of the operator who has to repair it by hand.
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
    // The Provider arm of the same dispatch. Bound and dropped so the connect
    // is refused immediately rather than waiting out `PROVIDER_TIMEOUT`.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("a loopback port");
    let api_base = format!("http://{}", listener.local_addr().expect("a bound address"));
    drop(listener);

    let identity = IdentityConfig {
        api_base: api_base.into(),
        ..configured()
    };
    let (_capabilities, _sessions, writeback) = resolve(&identity, Timing::default());
    assert!(matches!(writeback, SignupWriteback::Provider(_)));

    let subject = Subject::new("user_fixture").expect("fixture subject is valid");
    assert_eq!(
        writeback
            .write_signup(&subject, "tn_fixture", "fleet:admin")
            .await,
        Err(MetadataUnwritten::Unreachable),
        "a configured client that cannot reach the provider must still say so"
    );
}

#[test]
fn an_issuer_that_derives_no_key_set_url_leaves_only_the_session_seam_unconfigured() {
    // `jwks_url` answers `None` when the issuer trims to nothing, which is the
    // one path into `Sessions::Unconfigured` that never builds a client at all.
    // The other two seams read `api_base`, not the issuer, so they must survive
    // it — the same one-seam-at-a-time degradation the unbuildable clients get.
    let identity = IdentityConfig {
        issuer: "/".into(),
        ..configured()
    };
    let (capabilities, sessions, writeback) = resolve(&identity, Timing::default());
    assert!(matches!(sessions, Sessions::Unconfigured(_)));
    assert!(matches!(capabilities, Capabilities::Provider(_)));
    assert!(matches!(writeback, SignupWriteback::Provider(_)));
}

#[tokio::test]
async fn unconfigured_sessions_refuse_cli_oauth_id_token() {
    let jwt = Presented::from_authorization("Bearer a.b.c").expect("valid jwt header");
    assert_eq!(
        Sessions::Unconfigured(NoVerifier)
            .verify_cli_id_token(&jwt)
            .await,
        Err(VerifyError::NotConfigured)
    );
}
