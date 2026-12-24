//! Pluggable identity providers (`clerk/` and `rauthy/`) behind shared `afd_auth`
//! and `afd_identity` seams.

mod api_keys;
mod backend;
pub mod clerk;
pub mod rauthy;

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_api_ingress::services::SignupMetadata;
use afd_auth::capability::{CapabilitySource, NoCapabilitySource};
use afd_auth::credential::Presented;
use afd_auth::directory::{CredentialDirectory, Digest, RunnerRecord};
use afd_auth::error::Unavailable;
use afd_auth::plane::Plane;
use afd_auth::principal::Subject;
use afd_auth::scope::ScopeSet;
use afd_auth::verifier::{NoVerifier, TokenVerifier, VerifiedClaims, VerifiedProfile, VerifyError};
use afd_db::Db;
use afd_identity::{
    HttpKeySet, JwksVerifier, MetadataUnwritten, ProviderCapabilities, ProviderClaims,
    ProviderMetadata,
};
use afd_state::Credentials;

pub use self::api_keys::ApiKeysBackend;
pub use self::backend::{IdentityBackend, IdentityBootContext};
pub use self::clerk::{ClerkBackend, resolve};
pub use self::rauthy::{RauthyApiKeys, RauthyBackend, RauthyClaims, RauthyCredentials};
use crate::error::BootFailure;
use crate::preflight::{IdentityConfig, IdentityProvider};

/// How long the provider has to answer a capability, metadata, or API-key call.
pub const PROVIDER_TIMEOUT: Duration = Duration::from_secs(5);

/// How long the key-set endpoint has to answer.
pub const KEY_SET_TIMEOUT: Duration = Duration::from_secs(5);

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

/// All identity-provider seams built once at boot by an [`IdentityBackend`].
#[derive(Debug)]
pub struct ResolvedIdentity {
    /// Live capability resolution (`ProviderCapabilities` over Clerk or Rauthy claims).
    pub capabilities: Capabilities,
    /// OIDC JWT verifier (browser sessions, CLI OAuth `id_token`s, and MCP access tokens).
    pub sessions: Sessions,
    /// Signup metadata writeback to the identity provider.
    pub signup_writeback: SignupWriteback,
    /// Provider-owned or self-hosted API-key verification + CRUD (`ak_...`).
    pub api_keys: ApiKeysBackend,
    /// Runner and user-subject directory (with JIT verified-email bootstrap in Rauthy mode).
    pub directory: Option<Directory>,
}

/// Builds all identity seams at boot by delegating to the configured [`IdentityBackend`].
///
/// # Errors
/// Returns [`BootFailure::Identity`] when boot-time discovery or JWKS priming fails.
pub async fn resolve_for_boot(
    identity: &IdentityConfig,
    timing: Timing,
    database: &Db,
    entropy: Entropy,
) -> Result<ResolvedIdentity, BootFailure> {
    let ctx = IdentityBootContext {
        identity,
        timing,
        database,
        entropy,
    };
    match identity.provider {
        IdentityProvider::Clerk => ClerkBackend.boot(ctx).await,
        IdentityProvider::Rauthy => RauthyBackend.boot(ctx).await,
    }
}

/// Runner and user-subject directory dispatched by identity provider.
#[derive(Debug, Clone)]
pub enum Directory {
    /// Hosted Clerk: users are created via Svix webhook; unprovisioned subjects fail closed.
    Clerk(Credentials),
    /// Self-hosted Rauthy: unknown subjects with verified OIDC email bootstrap JIT.
    Rauthy(RauthyCredentials),
}

impl CredentialDirectory for Directory {
    async fn resolve_runner(&self, digest: &Digest) -> Result<Option<RunnerRecord>, Unavailable> {
        match self {
            Self::Clerk(credentials) => credentials.resolve_runner(digest).await,
            Self::Rauthy(credentials) => credentials.resolve_runner(digest).await,
        }
    }

    async fn resolve_subject(&self, subject: &Subject) -> Result<Option<Uuid7>, Unavailable> {
        match self {
            Self::Clerk(credentials) => credentials.resolve_subject(subject).await,
            Self::Rauthy(credentials) => credentials.resolve_subject(subject).await,
        }
    }

    async fn resolve_or_bootstrap(
        &self,
        subject: &Subject,
        profile: Option<&VerifiedProfile>,
        presented: &Presented,
    ) -> Result<Option<Uuid7>, Unavailable> {
        match self {
            Self::Clerk(credentials) => {
                credentials
                    .resolve_or_bootstrap(subject, profile, presented)
                    .await
            }
            Self::Rauthy(credentials) => {
                credentials
                    .resolve_or_bootstrap(subject, profile, presented)
                    .await
            }
        }
    }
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

/// What a subject may do, served through [`ProviderCapabilities`] for every active provider.
#[derive(Debug, Clone)]
pub enum Capabilities {
    /// Hosted Clerk claims behind the shared freshness and stale-grace cache.
    Clerk(Box<ProviderCapabilities<ProviderClaims>>),
    /// Self-hosted Rauthy claims behind the same shared freshness and stale-grace cache.
    Rauthy(Box<ProviderCapabilities<RauthyClaims>>),
    /// No provider. Every capability read is an outage, by design.
    Unconfigured(NoCapabilitySource),
}

impl Capabilities {
    /// Immediately evicts cached fresh and stale capabilities for `subject`.
    pub async fn evict(&self, subject: &Subject) {
        match self {
            Self::Clerk(provider) => provider.evict(subject).await,
            Self::Rauthy(provider) => provider.evict(subject).await,
            Self::Unconfigured(_) => {}
        }
    }
}

impl CapabilitySource for Capabilities {
    async fn capabilities(&self, subject: &Subject) -> Result<ScopeSet, Unavailable> {
        match self {
            Self::Clerk(provider) => provider.capabilities(subject).await,
            Self::Rauthy(provider) => provider.capabilities(subject).await,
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

#[cfg(test)]
pub(crate) mod test_stub;
#[cfg(test)]
mod tests;
