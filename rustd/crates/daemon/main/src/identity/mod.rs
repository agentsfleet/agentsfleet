//! The identity provider this deployment has, or the fail-closed refusal it has instead.

mod api_keys;

use std::sync::Arc;
use std::time::Duration;

use afd_api_ingress::services::SignupMetadata;
use afd_auth::api_key::NoApiKeyVerifier;
use afd_auth::capability::{CapabilitySource, NoCapabilitySource};
use afd_auth::credential::Presented;
use afd_auth::error::Unavailable;
use afd_auth::plane::Plane;
use afd_auth::principal::Subject;
use afd_auth::scope::ScopeSet;
use afd_auth::verifier::{NoVerifier, TokenVerifier, VerifiedClaims, VerifyError};
use afd_identity::{
    ApiKeyStoreError, ClaimUnavailable, ClerkApiKeys, HttpKeySet, JwksVerifier, MetadataUnwritten,
    ProviderCapabilities, ProviderClaims, ProviderMetadata, VerifierConfig, jwks_url,
};

use crate::preflight::IdentityConfig;

pub use self::api_keys::ApiKeysBackend;

/// How long the provider has to answer a capability, metadata, or API-key call.
pub const PROVIDER_TIMEOUT: Duration = Duration::from_secs(5);

/// How long the key-set endpoint has to answer.
pub const KEY_SET_TIMEOUT: Duration = Duration::from_secs(5);

/// All four identity-provider seams built once at boot.
#[derive(Debug)]
pub struct ResolvedIdentity {
    /// Live capability resolution with bounded Moka cache.
    pub capabilities: Capabilities,
    /// OIDC JWT verifier (browser sessions and CLI OAuth `id_token`s).
    pub sessions: Sessions,
    /// Signup metadata writeback to the identity provider.
    pub signup_writeback: SignupWriteback,
    /// Provider-owned API-key verification + CRUD (`ak_...`).
    pub api_keys: ApiKeysBackend,
}

/// Whether a new account's tenant can be told to the provider.
#[derive(Debug)]
pub enum SignupWriteback {
    /// A configured provider.
    Provider(ProviderMetadata),
    /// No provider client.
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
#[derive(Debug, Clone, Copy)]
pub struct NoWriteback;

impl SignupMetadata for NoWriteback {
    fn write_signup(
        &self,
        _subject: &Subject,
        _tenant_id: &str,
        _scopes: &str,
    ) -> impl Future<Output = Result<(), MetadataUnwritten>> + Send {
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

impl Capabilities {
    /// Immediately evicts cached fresh and stale capabilities for `subject`.
    pub async fn evict(&self, subject: &Subject) {
        if let Self::Provider(provider) = self {
            provider.evict(subject).await;
        }
    }
}

impl CapabilitySource for Capabilities {
    async fn capabilities(&self, subject: &Subject) -> Result<ScopeSet, Unavailable> {
        match self {
            Self::Provider(provider) => provider.capabilities(subject).await,
            Self::Unconfigured(absent) => absent.capabilities(subject).await,
        }
    }
}

/// Whether a signed token is genuine, and what it was issued for.
#[derive(Debug, Clone)]
pub enum Sessions {
    /// A configured issuer, verified against its published key set.
    Jwks(Arc<JwksVerifier<HttpKeySet>>),
    /// No issuer. Tokens are refused.
    Unconfigured(NoVerifier),
}

impl TokenVerifier for Sessions {
    async fn verify(
        &self,
        plane: Plane,
        presented: &Presented,
    ) -> Result<VerifiedClaims, VerifyError> {
        match self {
            Self::Jwks(verifier) => verifier.verify(plane, presented).await,
            Self::Unconfigured(absent) => absent.verify(plane, presented).await,
        }
    }
}

/// Builds all four identity seams from what an operator configured.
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

/// How long calls to the identity provider may take, and how long its
/// signing keys are trusted.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// One capability read, metadata write, or API-key call.
    pub provider_timeout: Duration,
    /// One key-set fetch.
    pub key_set_timeout: Duration,
    /// How long a fetched key set is served without asking again.
    pub key_set_ttl: Duration,
    /// How long past that a set is still served after a failed refetch.
    pub key_set_stale_grace: Duration,
    /// The shortest gap between two key-set fetches.
    pub key_set_refresh_min_interval: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            provider_timeout: PROVIDER_TIMEOUT,
            key_set_timeout: KEY_SET_TIMEOUT,
            key_set_ttl: afd_identity::jwks::cache::DEFAULT_TTL,
            key_set_stale_grace: afd_identity::jwks::cache::STALE_GRACE,
            key_set_refresh_min_interval: afd_identity::jwks::cache::REFRESH_MIN_INTERVAL,
        }
    }
}

fn resolve_with<C, K, M, A>(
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
    }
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

fn build_api_keys(
    identity: &IdentityConfig,
    timeout: Duration,
) -> Result<ClerkApiKeys, ApiKeyStoreError> {
    ClerkApiKeys::new(
        &identity.api_base,
        identity.secret.clone(),
        timeout,
        &identity.transport,
    )
}

fn log_seam_unavailable(event: &'static str, detail: &'static str) {
    let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
    let message = format_args!("{detail}");
    tracing::error!(message, error_code, event);
}

fn api_keys_backend<A>(identity: &IdentityConfig, build: A) -> ApiKeysBackend
where
    A: FnOnce(&IdentityConfig) -> Result<ClerkApiKeys, ApiKeyStoreError>,
{
    match build(identity) {
        Ok(client) => ApiKeysBackend::Clerk(Arc::new(client)),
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

fn build_key_set(
    identity: &IdentityConfig,
    url: String,
    timeout: Duration,
) -> Result<HttpKeySet, VerifyError> {
    HttpKeySet::new(url, timeout, &identity.transport)
}

fn capabilities<C>(identity: &IdentityConfig, build: C) -> Capabilities
where
    C: FnOnce(&IdentityConfig) -> Result<ProviderClaims, ClaimUnavailable>,
{
    match build(identity) {
        Ok(claims) => Capabilities::Provider(Box::new(ProviderCapabilities::new(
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
        Ok(key_set) => {
            let mut config =
                VerifierConfig::new(identity.issuer.clone(), identity.audience.clone())
                    .with_client_id(identity.client_id.clone())
                    .with_mcp_resource(identity.mcp.as_ref().map(|mcp| mcp.resource().into()));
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
            log_seam_unavailable(
                "key_set_client_unavailable",
                "no HTTP client for the key-set endpoint — every session token \
                 will answer unavailable",
            );
            Sessions::Unconfigured(NoVerifier)
        }
    }
}

#[cfg(test)]
pub(crate) mod test_stub;
#[cfg(test)]
mod tests;
