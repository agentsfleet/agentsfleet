//! Hosted Clerk identity backend (`IDENTITY_PROVIDER=clerk`).

pub mod api_keys;

use std::sync::Arc;
use std::time::Duration;

use afd_auth::api_key::NoApiKeyVerifier;
use afd_auth::capability::NoCapabilitySource;
use afd_auth::verifier::{NoVerifier, VerifyError};
use afd_identity::{
    ApiKeyStoreError, ClaimUnavailable, ClerkApiKeys, HttpKeySet, JwksVerifier, MetadataUnwritten,
    ProviderCapabilities, ProviderClaims, ProviderMetadata, jwks_url,
};
use afd_state::Credentials;

pub use self::api_keys::ClerkApiKeyAdapter;
use super::backend::{
    IdentityBackend, IdentityBootContext, build_key_set, log_seam_unavailable, verifier_config,
};
use super::{
    ApiKeysBackend, Capabilities, Directory, NoWriteback, ResolvedIdentity, Sessions,
    SignupWriteback, Timing,
};
use crate::error::BootFailure;
use crate::preflight::IdentityConfig;

/// Hosted Clerk provider plugin assembling Clerk REST, JWKS, and webhook-backed Postgres seams.
#[derive(Debug, Clone, Copy, Default)]
pub struct ClerkBackend;

impl IdentityBackend for ClerkBackend {
    fn boot(
        &self,
        ctx: IdentityBootContext<'_>,
    ) -> impl Future<Output = Result<ResolvedIdentity, BootFailure>> + Send {
        let mut resolved = resolve(ctx.identity, ctx.timing);
        resolved.directory = Some(Directory::Clerk(Credentials::new(ctx.database.clone())));
        std::future::ready(Ok(resolved))
    }
}

/// Builds all Clerk identity seams synchronously from validated preflight settings.
#[must_use]
pub fn resolve(identity: &IdentityConfig, timing: Timing) -> ResolvedIdentity {
    resolve_with(
        identity,
        timing,
        |identity| build_claims(identity, timing.provider_timeout),
        build_key_set,
        |identity| build_metadata(identity, timing.provider_timeout),
        |identity| build_api_keys(identity, timing.provider_timeout),
    )
}

pub(super) fn resolve_with<C, K, M, A>(
    identity: &IdentityConfig,
    timing: Timing,
    claim_builder: C,
    key_set_builder: K,
    metadata_builder: M,
    api_key_builder: A,
) -> ResolvedIdentity
where
    C: FnOnce(&IdentityConfig) -> Result<ProviderClaims, ClaimUnavailable>,
    K: FnOnce(&IdentityConfig, String, Duration) -> Result<HttpKeySet, VerifyError>,
    M: FnOnce(&IdentityConfig) -> Result<ProviderMetadata, MetadataUnwritten>,
    A: FnOnce(&IdentityConfig) -> Result<ClerkApiKeys, ApiKeyStoreError>,
{
    ResolvedIdentity {
        capabilities: capabilities(identity, claim_builder),
        sessions: sessions(identity, timing, key_set_builder),
        signup_writeback: writeback(identity, metadata_builder),
        api_keys: api_keys_backend(identity, api_key_builder),
        directory: None,
    }
}

pub(super) fn build_claims(
    identity: &IdentityConfig,
    timeout: Duration,
) -> Result<ProviderClaims, ClaimUnavailable> {
    let clerk = identity
        .clerk
        .as_ref()
        .ok_or(ClaimUnavailable::Unreachable)?;
    ProviderClaims::new(
        clerk.api_base.clone(),
        clerk.secret.clone(),
        timeout,
        &identity.transport,
    )
}

pub(super) fn build_metadata(
    identity: &IdentityConfig,
    timeout: Duration,
) -> Result<ProviderMetadata, MetadataUnwritten> {
    let clerk = identity
        .clerk
        .as_ref()
        .ok_or(MetadataUnwritten::Unreachable)?;
    ProviderMetadata::new(
        clerk.api_base.clone(),
        clerk.secret.clone(),
        timeout,
        &identity.transport,
    )
}

pub(super) fn build_api_keys(
    identity: &IdentityConfig,
    timeout: Duration,
) -> Result<ClerkApiKeys, ApiKeyStoreError> {
    let clerk = identity
        .clerk
        .as_ref()
        .ok_or(ApiKeyStoreError::Unavailable)?;
    ClerkApiKeys::new(
        &clerk.api_base,
        clerk.secret.clone(),
        timeout,
        &identity.transport,
    )
}

fn api_keys_backend<A>(identity: &IdentityConfig, build: A) -> ApiKeysBackend
where
    A: FnOnce(&IdentityConfig) -> Result<ClerkApiKeys, ApiKeyStoreError>,
{
    match build(identity) {
        Ok(client) => ApiKeysBackend::Clerk(ClerkApiKeyAdapter::new(client)),
        Err(_unbuildable) => {
            log_seam_unavailable(
                "identity_api_keys_unavailable",
                "no HTTP client for identity-provider API keys — every ak_ verification \
                 and API-key operation will fail closed",
            );
            ApiKeysBackend::Unconfigured(NoApiKeyVerifier)
        }
    }
}

fn writeback<M>(identity: &IdentityConfig, build: M) -> SignupWriteback
where
    M: FnOnce(&IdentityConfig) -> Result<ProviderMetadata, MetadataUnwritten>,
{
    match build(identity) {
        Ok(metadata) => SignupWriteback::Provider(metadata),
        Err(_unbuildable) => {
            log_seam_unavailable(
                "identity_writeback_unavailable",
                "no HTTP client for the identity provider — every new account's \
                 tenant will go unwritten and its next token will carry none",
            );
            SignupWriteback::Unconfigured(NoWriteback)
        }
    }
}

fn capabilities<C>(identity: &IdentityConfig, build: C) -> Capabilities
where
    C: FnOnce(&IdentityConfig) -> Result<ProviderClaims, ClaimUnavailable>,
{
    match build(identity) {
        Ok(claims) => Capabilities::Clerk(Box::new(ProviderCapabilities::new(
            claims,
            Arc::new(af_core::clock::SystemClock),
        ))),
        Err(_unbuildable) => {
            log_seam_unavailable(
                "identity_client_unavailable",
                "no HTTP client for the identity provider — every tenant-plane \
                 capability read will answer unavailable",
            );
            Capabilities::Unconfigured(NoCapabilitySource)
        }
    }
}

fn sessions<K>(identity: &IdentityConfig, timing: Timing, build: K) -> Sessions
where
    K: FnOnce(&IdentityConfig, String, Duration) -> Result<HttpKeySet, VerifyError>,
{
    let Some(url) = jwks_url(identity.jwks_url.as_deref(), Some(&identity.issuer)) else {
        return Sessions::Unconfigured(NoVerifier);
    };
    match build(identity, url, timing.key_set_timeout) {
        Ok(key_set) => Sessions::Jwks(Arc::new(JwksVerifier::new(
            key_set,
            verifier_config(identity, timing),
            Arc::new(af_core::clock::SystemClock),
        ))),
        Err(_unbuildable) => {
            log_seam_unavailable(
                "key_set_client_unavailable",
                "no HTTP client for the key-set endpoint — every session token \
                 will answer unavailable",
            );
            Sessions::Unconfigured(NoVerifier)
        }
    }
}
