//! Cohesive pluggable identity layer unifying [`Clerk`] and [`Rauthy`] behind
//! one runtime [`Identity`] handle and shared `afd_auth` / `afd_identity` seams.

pub mod clerk;
mod oidc;
pub mod provisioning;
pub mod rauthy;

use std::sync::Arc;

use af_core::id::Uuid7;
use af_core::paging::Page;
use af_crypto::entropy::Entropy;
use afd_api_ingress::services::SignupMetadata;
use afd_api_tenant::services::TenantKeys;
use afd_auth::account::{AccountResolver, SubjectContext};
use afd_auth::api_key::{ApiKeyVerifier, ApiKeyVerifyError, NoApiKeyVerifier, VerifiedApiKey};
use afd_auth::capability::{CapabilitySource, NoCapabilitySource};
use afd_auth::credential::Presented;
use afd_auth::error::Unavailable;
use afd_auth::plane::Plane;
use afd_auth::principal::Subject;
use afd_auth::scope::ScopeSet;
use afd_auth::verifier::{NoVerifier, TokenVerifier, VerifiedClaims, VerifyError};
use afd_db::Db;
use afd_identity::MetadataUnwritten;
use afd_tenant::apikey::{
    ApiKeySort, Deactivation, KeyId, Listing, MintRequest, Revealed, Revoked,
};
use afd_tenant::error as tenant_error;
use jiff::Timestamp;

pub use self::clerk::Clerk;
pub use self::oidc::{KEY_SET_TIMEOUT, PROVIDER_TIMEOUT, Timing};
pub use self::provisioning::{OidcProfiles, ProfileSource, ProvisioningAccounts};
pub use self::rauthy::{Rauthy, RauthyApiKeys, RauthyClaims};
use crate::error::BootFailure;
use crate::preflight::{IdentityConfig, IdentityProvider};

/// Complete runtime behavior every identity provider (`Clerk`, `Rauthy`, or any
/// future `OpenID` Connect backend) implements.
pub trait IdentityService:
    AccountResolver
    + CapabilitySource
    + TokenVerifier
    + ApiKeyVerifier
    + TenantKeys
    + SignupMetadata
    + Send
    + Sync
    + std::fmt::Debug
{
    /// Whether this provider has an active capability source for tenant traffic.
    fn is_configured(&self) -> bool;

    /// Evicts cached subject state (capabilities, verified API keys) after user deletion.
    fn evict_subject(&self, subject: &Subject) -> impl Future<Output = ()> + Send;
}

/// Active identity provider handle shared across every serving plane.
///
/// Cheaply cloneable (`Arc`), impossible to mix seams from two providers, and
/// fail-closed when constructed as [`Identity::unconfigured`].
#[derive(Debug, Clone)]
pub struct Identity(Arc<Provider>);

#[derive(Debug)]
enum Provider {
    Clerk(Box<Clerk>),
    Rauthy(Box<Rauthy>),
    Unconfigured,
}

impl Identity {
    /// Opens the configured identity provider for this daemon process.
    ///
    /// # Errors
    /// Returns [`BootFailure::Identity`] when boot-time discovery or JWKS
    /// priming fails.
    pub async fn open(
        config: &IdentityConfig,
        timing: Timing,
        database: &Db,
        entropy: Entropy,
    ) -> Result<Self, BootFailure> {
        match &config.provider {
            IdentityProvider::Clerk(clerk_cfg) => Ok(Self::from_clerk(Clerk::new(
                config, clerk_cfg, timing, database,
            ))),
            IdentityProvider::Rauthy => Ok(Self(Arc::new(Provider::Rauthy(Box::new(
                Rauthy::open(config, timing, database, entropy).await?,
            ))))),
        }
    }

    /// Wraps a constructed [`Clerk`] instance as an [`Identity`] handle.
    #[must_use]
    pub fn from_clerk(clerk: Clerk) -> Self {
        Self(Arc::new(Provider::Clerk(Box::new(clerk))))
    }

    /// A fail-closed stand-in with no configured provider.
    #[must_use]
    pub fn unconfigured() -> Self {
        Self(Arc::new(Provider::Unconfigured))
    }

    /// Whether the active provider can serve tenant-plane capability reads.
    #[must_use]
    pub fn is_configured(&self) -> bool {
        match self.0.as_ref() {
            Provider::Clerk(clerk) => clerk.is_configured(),
            Provider::Rauthy(rauthy) => rauthy.is_configured(),
            Provider::Unconfigured => false,
        }
    }

    /// Evicts cached subject state (capabilities and verified API keys) after account deletion.
    pub async fn evict_subject(&self, subject: &Subject) {
        match self.0.as_ref() {
            Provider::Clerk(clerk) => clerk.evict_subject(subject).await,
            Provider::Rauthy(rauthy) => rauthy.evict_subject(subject).await,
            Provider::Unconfigured => {}
        }
    }
}

impl AccountResolver for Identity {
    async fn resolve_subject(&self, subject: &Subject) -> Result<Option<Uuid7>, Unavailable> {
        match self.0.as_ref() {
            Provider::Clerk(clerk) => clerk.resolve_subject(subject).await,
            Provider::Rauthy(rauthy) => rauthy.resolve_subject(subject).await,
            Provider::Unconfigured => Ok(None),
        }
    }

    async fn resolve_account(&self, ctx: SubjectContext<'_>) -> Result<Option<Uuid7>, Unavailable> {
        match self.0.as_ref() {
            Provider::Clerk(clerk) => clerk.resolve_account(ctx).await,
            Provider::Rauthy(rauthy) => rauthy.resolve_account(ctx).await,
            Provider::Unconfigured => Ok(None),
        }
    }
}

impl CapabilitySource for Identity {
    async fn capabilities(&self, subject: &Subject) -> Result<ScopeSet, Unavailable> {
        match self.0.as_ref() {
            Provider::Clerk(clerk) => clerk.capabilities(subject).await,
            Provider::Rauthy(rauthy) => rauthy.capabilities(subject).await,
            Provider::Unconfigured => NoCapabilitySource.capabilities(subject).await,
        }
    }
}

impl TokenVerifier for Identity {
    async fn verify(
        &self,
        plane: Plane,
        presented: &Presented,
    ) -> Result<VerifiedClaims, VerifyError> {
        match self.0.as_ref() {
            Provider::Clerk(clerk) => clerk.verify(plane, presented).await,
            Provider::Rauthy(rauthy) => rauthy.verify(plane, presented).await,
            Provider::Unconfigured => NoVerifier.verify(plane, presented).await,
        }
    }
}

impl ApiKeyVerifier for Identity {
    async fn verify_api_key(
        &self,
        presented: &Presented,
    ) -> Result<VerifiedApiKey, ApiKeyVerifyError> {
        match self.0.as_ref() {
            Provider::Clerk(clerk) => clerk.verify_api_key(presented).await,
            Provider::Rauthy(rauthy) => rauthy.verify_api_key(presented).await,
            Provider::Unconfigured => NoApiKeyVerifier.verify_api_key(presented).await,
        }
    }
}

impl TenantKeys for Identity {
    async fn mint(
        &self,
        request: &MintRequest<'_>,
        now: Timestamp,
    ) -> afd_tenant::Result<Revealed> {
        match self.0.as_ref() {
            Provider::Clerk(clerk) => clerk.mint(request, now).await,
            Provider::Rauthy(rauthy) => rauthy.mint(request, now).await,
            Provider::Unconfigured => Err(tenant_error::provider_unavailable()),
        }
    }

    async fn list(
        &self,
        subject: &Subject,
        page: &Page<ApiKeySort>,
    ) -> afd_tenant::Result<Listing> {
        match self.0.as_ref() {
            Provider::Clerk(clerk) => clerk.list(subject, page).await,
            Provider::Rauthy(rauthy) => rauthy.list(subject, page).await,
            Provider::Unconfigured => Err(tenant_error::provider_unavailable()),
        }
    }

    async fn revoke(
        &self,
        subject: &Subject,
        key: KeyId<'_>,
        intent: Deactivation,
    ) -> afd_tenant::Result<Revoked> {
        match self.0.as_ref() {
            Provider::Clerk(clerk) => clerk.revoke(subject, key, intent).await,
            Provider::Rauthy(rauthy) => rauthy.revoke(subject, key, intent).await,
            Provider::Unconfigured => Err(tenant_error::provider_unavailable()),
        }
    }

    async fn delete(&self, subject: &Subject, key: KeyId<'_>) -> afd_tenant::Result<()> {
        match self.0.as_ref() {
            Provider::Clerk(clerk) => clerk.delete(subject, key).await,
            Provider::Rauthy(rauthy) => rauthy.delete(subject, key).await,
            Provider::Unconfigured => Err(tenant_error::provider_unavailable()),
        }
    }
}

impl SignupMetadata for Identity {
    async fn write_signup(
        &self,
        subject: &Subject,
        tenant_id: &str,
        scopes: &str,
    ) -> Result<(), MetadataUnwritten> {
        match self.0.as_ref() {
            Provider::Clerk(clerk) => clerk.write_signup(subject, tenant_id, scopes).await,
            Provider::Rauthy(rauthy) => rauthy.write_signup(subject, tenant_id, scopes).await,
            Provider::Unconfigured => Err(MetadataUnwritten::Unreachable),
        }
    }
}

#[cfg(test)]
pub(crate) mod test_stub;
#[cfg(test)]
mod tests;
