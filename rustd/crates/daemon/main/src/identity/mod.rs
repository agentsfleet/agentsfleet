//! The identity provider this deployment has, or the refusal it has instead.
//!
//! Two seams — what a person may do, and whether a session token is genuine —
//! and both are reachable only when an operator has configured a provider.
//!
//! Each is an enum with two variants, so what an unset knob does is the
//! variant's own body rather than an optional every call site has to trace. An
//! unconfigured provider is an OUTAGE — `UZ-AUTH-004`, 503 — never an
//! empty capability set: an empty set would authenticate a caller and then
//! refuse them at every gate as though they had been narrowed to nothing, which
//! is indistinguishable from a real demotion.
//!
//! # What the runner plane consults: neither seam
//!
//! A runner token resolves through Postgres and derives its capabilities from
//! the credential class, so neither seam is read on any `/v1/runners/me`
//! request. That is why an unbuildable provider degrades the tenant surface
//! alone and never the runner plane. It is NOT a licence to boot without one:
//! `preflight` requires the provider knobs, so the unconfigured variants below
//! are reachable only from a construction failure, never from an operator who
//! set nothing.

use std::sync::Arc;
use std::time::Duration;

use afd_api_ingress::services::SignupMetadata;
use afd_auth::capability::{CapabilitySource, NoCapabilitySource};
use afd_auth::credential::Presented;
use afd_auth::error::Unavailable;
use afd_auth::principal::Subject;
use afd_auth::scope::ScopeSet;
use afd_auth::verifier::{NoVerifier, TokenVerifier, VerifiedClaims, VerifyError};
use afd_identity::{
    ClaimUnavailable, HttpKeySet, JwksVerifier, MetadataUnwritten, ProviderCapabilities,
    ProviderClaims, ProviderMetadata, VerifierConfig, jwks_url,
};

use crate::preflight::IdentityConfig;

/// How long the provider has to answer a capability read.
///
/// Shorter than any request budget it sits inside: a gate that waits longer
/// than the caller will is a gate that turns a slow provider into a timeout the
/// caller reports instead.
pub const PROVIDER_TIMEOUT: Duration = Duration::from_secs(5);

/// How long the key-set endpoint has to answer.
pub const KEY_SET_TIMEOUT: Duration = Duration::from_secs(5);

/// Whether a new account's tenant can be told to the provider.
#[derive(Debug)]
pub enum SignupWriteback {
    /// A configured provider. The write is attempted and its outcome logged.
    Provider(ProviderMetadata),
    /// No provider client. Every writeback is an outage, by design — and one
    /// that is announced at boot rather than discovered per signup.
    Unconfigured(NoWriteback),
}

impl SignupMetadata for SignupWriteback {
    async fn write_signup(
        &self,
        subject: &Subject,
        tenant_id: &str,
        scopes: &str,
    ) -> Result<(), MetadataUnwritten> {
        match self {
            Self::Provider(provider) => provider.write_signup(subject, tenant_id, scopes).await,
            Self::Unconfigured(absent) => absent.write_signup(subject, tenant_id, scopes).await,
        }
    }
}

/// The writeback a deployment with no provider client has.
///
/// Refuses rather than silently succeeding: a signup whose tenant never
/// reached the provider mints tokens that every gate turns away, and a seam
/// that answered `Ok` would hide exactly the outage an operator has to repair.
#[derive(Debug, Clone, Copy)]
pub struct NoWriteback;

impl SignupMetadata for NoWriteback {
    fn write_signup(
        &self,
        _subject: &Subject,
        _tenant_id: &str,
        _scopes: &str,
    ) -> impl Future<Output = Result<(), MetadataUnwritten>> + Send {
        // Ready rather than `async`: there is nothing to await, and an `async`
        // body with no await is a future that only looks like it does work.
        std::future::ready(Err(MetadataUnwritten::Unreachable))
    }
}

/// What a subject may do, if anyone can be asked.
#[derive(Debug, Clone)]
pub enum Capabilities {
    /// A configured provider, behind the documented freshness windows.
    Provider(Box<ProviderCapabilities<ProviderClaims>>),
    /// No provider. Every capability read is an outage, by design.
    Unconfigured(NoCapabilitySource),
}

impl CapabilitySource for Capabilities {
    async fn capabilities(&self, subject: &Subject) -> Result<ScopeSet, Unavailable> {
        match self {
            Self::Provider(provider) => provider.capabilities(subject).await,
            Self::Unconfigured(absent) => absent.capabilities(subject).await,
        }
    }
}

/// Whether a session token is genuine, if anything can check.
///
/// The verifier is shared rather than cloned: it owns a key-set cache, and two
/// copies would be two caches fetching on their own schedules.
#[derive(Debug, Clone)]
pub enum Sessions {
    /// A configured issuer, verified against its published key set.
    Jwks(Arc<JwksVerifier<HttpKeySet>>),
    /// No issuer. A session token is refused; the marked classes still resolve.
    Unconfigured(NoVerifier),
}

impl TokenVerifier for Sessions {
    async fn verify(&self, presented: &Presented) -> Result<VerifiedClaims, VerifyError> {
        match self {
            Self::Jwks(verifier) => verifier.verify(presented).await,
            Self::Unconfigured(absent) => absent.verify(presented).await,
        }
    }
}

/// Builds both seams from what an operator configured.
///
/// Answers the unconfigured pair when a configured provider cannot be
/// CONSTRUCTED — a client builder that fails, or an issuer no key-set URL can
/// be derived from. That is deliberately not a boot refusal: the failure is a
/// client, not a credential, so it says the tenant surface is unavailable
/// rather than taking a healthy runner plane down with it. Preflight has
/// already refused the boot if a knob was missing, so an absent provider can no
/// longer reach this function at all.
#[must_use]
pub fn resolve(
    identity: &IdentityConfig,
    timing: Timing,
) -> (Capabilities, Sessions, SignupWriteback) {
    resolve_with(
        identity,
        timing,
        |identity| build_claims(identity, timing.provider_timeout),
        build_key_set,
        |identity| build_metadata(identity, timing.provider_timeout),
    )
}

/// How long calls to the identity provider may take, and how long its
/// signing keys and capability claims are trusted.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// One capability read or metadata write; see [`PROVIDER_TIMEOUT`].
    pub provider_timeout: Duration,
    /// One key-set fetch; see [`KEY_SET_TIMEOUT`].
    pub key_set_timeout: Duration,
    /// How long a fetched key set is served without asking again.
    pub key_set_ttl: Duration,
    /// How long past that a set is still served after a failed refetch.
    pub key_set_stale_grace: Duration,
    /// The shortest gap between two key-set fetches.
    pub key_set_refresh_min_interval: Duration,
    /// How long a fetched capability claim is served fresh.
    pub capability_ttl: Duration,
    /// How long a stale capability claim is served during an outage.
    pub capability_stale_grace: Duration,
    /// Maximum distinct subjects held in the capability cache.
    pub capability_cache_count: u64,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            provider_timeout: PROVIDER_TIMEOUT,
            key_set_timeout: KEY_SET_TIMEOUT,
            key_set_ttl: afd_identity::jwks::cache::DEFAULT_TTL,
            key_set_stale_grace: afd_identity::jwks::cache::STALE_GRACE,
            key_set_refresh_min_interval: afd_identity::jwks::cache::REFRESH_MIN_INTERVAL,
            capability_ttl: afd_identity::capability::DEFAULT_TTL,
            capability_stale_grace: afd_identity::capability::DEFAULT_STALE_CEILING,
            capability_cache_count: afd_identity::capability::MAX_CACHED_SUBJECTS,
        }
    }
}

fn resolve_with<C, K, M>(
    identity: &IdentityConfig,
    timing: Timing,
    claim_builder: C,
    key_set_builder: K,
    metadata_builder: M,
) -> (Capabilities, Sessions, SignupWriteback)
where
    C: FnOnce(&IdentityConfig) -> Result<ProviderClaims, ClaimUnavailable>,
    K: FnOnce(&IdentityConfig, String, Duration) -> Result<HttpKeySet, VerifyError>,
    M: FnOnce(&IdentityConfig) -> Result<ProviderMetadata, MetadataUnwritten>,
{
    (
        capabilities(identity, timing, claim_builder),
        sessions(identity, timing, key_set_builder),
        writeback(identity, metadata_builder),
    )
}

fn build_claims(
    identity: &IdentityConfig,
    timeout: Duration,
) -> Result<ProviderClaims, ClaimUnavailable> {
    ProviderClaims::new(
        identity.api_base.clone(),
        identity.secret.clone(),
        timeout,
        &identity.transport,
    )
}

fn build_metadata(
    identity: &IdentityConfig,
    timeout: Duration,
) -> Result<ProviderMetadata, MetadataUnwritten> {
    ProviderMetadata::new(
        identity.api_base.clone(),
        identity.secret.clone(),
        timeout,
        &identity.transport,
    )
}

/// The signup-writeback seam for a configured provider.
///
/// Announced at boot like the capability seam, and for a sharper reason: the
/// writeback runs AFTER a tenant row is committed, so a deployment that cannot
/// build a client opens accounts whose next token carries no tenant. That is
/// worth a line at startup rather than one per signup.
fn writeback<M>(identity: &IdentityConfig, build: M) -> SignupWriteback
where
    M: FnOnce(&IdentityConfig) -> Result<ProviderMetadata, MetadataUnwritten>,
{
    match build(identity) {
        Ok(metadata) => SignupWriteback::Provider(metadata),
        Err(_unbuildable) => {
            // Hoisted: the `log` bridge duplicates field expressions and
            // llvm-cov scores the dead copy.
            let code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
            {
                let (error_code, event, message) = (
                    &code,
                    &"identity_writeback_unavailable",
                    format_args!(
                        "no HTTP client for the identity provider — every new account's \
                 tenant will go unwritten and its next token will carry none"
                    ),
                );
                tracing::error!(message, error_code, event);
            };
            SignupWriteback::Unconfigured(NoWriteback)
        }
    }
}

fn build_key_set(
    identity: &IdentityConfig,
    url: String,
    timeout: Duration,
) -> Result<HttpKeySet, VerifyError> {
    HttpKeySet::new(url, timeout, &identity.transport)
}

/// The capability seam for a configured provider.
fn capabilities<C>(identity: &IdentityConfig, timing: Timing, build: C) -> Capabilities
where
    C: FnOnce(&IdentityConfig) -> Result<ProviderClaims, ClaimUnavailable>,
{
    match build(identity) {
        Ok(claims) => Capabilities::Provider(Box::new(ProviderCapabilities::with_policy(
            claims,
            Arc::new(af_core::clock::SystemClock),
            timing.capability_ttl,
            timing.capability_stale_grace,
            timing.capability_cache_count,
        ))),
        Err(_unbuildable) => {
            let code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
            let (error_code, event, message) = (
                &code,
                &"identity_client_unavailable",
                format_args!(
                    "no HTTP client for the identity provider — every tenant-plane \
                     capability read will answer unavailable"
                ),
            );
            tracing::error!(message, error_code, event);
            Capabilities::Unconfigured(NoCapabilitySource)
        }
    }
}

/// The session seam for a configured issuer.
fn sessions<K>(identity: &IdentityConfig, timing: Timing, build: K) -> Sessions
where
    K: FnOnce(&IdentityConfig, String, Duration) -> Result<HttpKeySet, VerifyError>,
{
    // The key-set URL is DERIVED from the issuer unless overridden, so the two
    // can never name different providers — the property `jwks_url` exists for.
    let Some(url) = jwks_url(identity.jwks_url.as_deref(), Some(&identity.issuer)) else {
        return Sessions::Unconfigured(NoVerifier);
    };
    match build(identity, url, timing.key_set_timeout) {
        Ok(key_set) => {
            let mut config =
                VerifierConfig::new(identity.issuer.clone(), identity.audience.clone());
            config.ttl = timing.key_set_ttl;
            config.stale_grace = timing.key_set_stale_grace;
            config.refresh_min_interval = timing.key_set_refresh_min_interval;
            Sessions::Jwks(Arc::new(JwksVerifier::new(
                key_set,
                config,
                Arc::new(af_core::clock::SystemClock),
            )))
        }
        Err(_unbuildable) => {
            let code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
            {
                let (error_code, event, message) = (
                    &code,
                    &"key_set_client_unavailable",
                    format_args!(
                        "no HTTP client for the key-set endpoint — every session token \
                 will answer unavailable"
                    ),
                );
                tracing::error!(message, error_code, event);
            };
            Sessions::Unconfigured(NoVerifier)
        }
    }
}

#[cfg(test)]
mod tests;
