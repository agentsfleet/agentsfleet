//! Clerk HTTP client builders with fail-closed degradation on client construction failure.

use std::sync::Arc;
use std::time::Duration;

use afd_auth::verifier::VerifyError;
use afd_identity::{
    ApiKeyStoreError, ClaimUnavailable, ClerkApiKeys, HttpKeySet, JwksVerifier, MetadataUnwritten,
    ProviderCapabilities, ProviderClaims, ProviderMetadata, jwks_url,
};

use super::api_keys::ClerkApiKeyAdapter;
use crate::identity::oidc::{Timing, log_seam_unavailable, verifier_config};
use crate::preflight::{ClerkConfig, IdentityConfig};

pub(crate) fn build_claims(
    identity: &IdentityConfig,
    clerk: &ClerkConfig,
    timeout: Duration,
) -> Result<ProviderClaims, ClaimUnavailable> {
    ProviderClaims::new(
        clerk.api_base.clone(),
        clerk.secret.clone(),
        timeout,
        &identity.transport,
    )
}

pub(crate) fn build_metadata(
    identity: &IdentityConfig,
    clerk: &ClerkConfig,
    timeout: Duration,
) -> Result<ProviderMetadata, MetadataUnwritten> {
    ProviderMetadata::new(
        clerk.api_base.clone(),
        clerk.secret.clone(),
        timeout,
        &identity.transport,
    )
}

pub(crate) fn build_api_keys(
    identity: &IdentityConfig,
    clerk: &ClerkConfig,
    timeout: Duration,
) -> Result<ClerkApiKeys, ApiKeyStoreError> {
    ClerkApiKeys::new(
        &clerk.api_base,
        clerk.secret.clone(),
        timeout,
        &identity.transport,
    )
}

pub(super) fn open_capabilities<C>(
    identity: &IdentityConfig,
    clerk: &ClerkConfig,
    build: C,
) -> Option<ProviderCapabilities<ProviderClaims>>
where
    C: FnOnce(&IdentityConfig, &ClerkConfig) -> Result<ProviderClaims, ClaimUnavailable>,
{
    match build(identity, clerk) {
        Ok(claims) => Some(ProviderCapabilities::new(
            claims,
            Arc::new(af_core::clock::SystemClock),
        )),
        Err(_unbuildable) => {
            log_seam_unavailable(
                "identity_client_unavailable",
                "no HTTP client for the identity provider — every tenant-plane \
                 capability read will answer unavailable",
            );
            None
        }
    }
}

pub(super) fn open_sessions<K>(
    identity: &IdentityConfig,
    timing: Timing,
    build: K,
) -> Option<JwksVerifier<HttpKeySet>>
where
    K: FnOnce(&IdentityConfig, String, Duration) -> Result<HttpKeySet, VerifyError>,
{
    let url = jwks_url(identity.jwks_url.as_deref(), Some(&identity.issuer))?;
    match build(identity, url, timing.key_set_timeout) {
        Ok(key_set) => Some(JwksVerifier::new(
            key_set,
            verifier_config(identity, timing),
            Arc::new(af_core::clock::SystemClock),
        )),
        Err(_unbuildable) => {
            log_seam_unavailable(
                "key_set_client_unavailable",
                "no HTTP client for the key-set endpoint — every session token \
                 will answer unavailable",
            );
            None
        }
    }
}

pub(super) fn open_writeback<M>(
    identity: &IdentityConfig,
    clerk: &ClerkConfig,
    build: M,
) -> Option<ProviderMetadata>
where
    M: FnOnce(&IdentityConfig, &ClerkConfig) -> Result<ProviderMetadata, MetadataUnwritten>,
{
    match build(identity, clerk) {
        Ok(metadata) => Some(metadata),
        Err(_unbuildable) => {
            log_seam_unavailable(
                "identity_writeback_unavailable",
                "no HTTP client for the identity provider — every new account's \
                 tenant will go unwritten and its next token will carry none",
            );
            None
        }
    }
}

pub(super) fn open_api_keys<A>(
    identity: &IdentityConfig,
    clerk: &ClerkConfig,
    build: A,
) -> Option<ClerkApiKeyAdapter>
where
    A: FnOnce(&IdentityConfig, &ClerkConfig) -> Result<ClerkApiKeys, ApiKeyStoreError>,
{
    match build(identity, clerk) {
        Ok(client) => Some(ClerkApiKeyAdapter::new(client)),
        Err(_unbuildable) => {
            log_seam_unavailable(
                "identity_api_keys_unavailable",
                "no HTTP client for identity-provider API keys — every ak_ verification \
                 and API-key operation will fail closed",
            );
            None
        }
    }
}
