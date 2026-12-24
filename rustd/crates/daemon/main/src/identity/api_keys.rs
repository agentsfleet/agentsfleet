//! API-key enum dispatcher unifying Clerk (`ClerkApiKeyAdapter`), Rauthy
//! (`RauthyApiKeys`), and fail-closed unconfigured deployments behind
//! [`ApiKeyVerifier`] and [`TenantKeys`].

use af_core::paging::Page;
use afd_api_tenant::services::TenantKeys;
use afd_auth::api_key::{ApiKeyVerifier, ApiKeyVerifyError, NoApiKeyVerifier, VerifiedApiKey};
use afd_auth::credential::Presented;
use afd_auth::principal::Subject;
use afd_tenant::apikey::{
    ApiKeySort, Deactivation, KeyId, Listing, MintRequest, Revealed, Revoked,
};
use afd_tenant::error as tenant_error;
use jiff::Timestamp;

use super::clerk::ClerkApiKeyAdapter;
use super::rauthy::RauthyApiKeys;

/// Provider-dispatched API-key backend (`ak_...`).
#[derive(Debug, Clone)]
pub enum ApiKeysBackend {
    /// Hosted Clerk Backend API (`v1/api_keys`).
    Clerk(ClerkApiKeyAdapter),
    /// Self-hosted Rauthy Postgres-backed API keys (`identity.api_keys`).
    Rauthy(RauthyApiKeys),
    /// No provider client configured; verification rejects and CRUD answers 503.
    Unconfigured(NoApiKeyVerifier),
}

impl ApiKeysBackend {
    /// Immediately evicts all cached verifications belonging to `subject`.
    pub fn evict_subject(&self, subject: &Subject) {
        if let Self::Clerk(adapter) = self {
            adapter.evict_subject(subject);
        }
    }
}

impl ApiKeyVerifier for ApiKeysBackend {
    async fn verify_api_key(
        &self,
        presented: &Presented,
    ) -> Result<VerifiedApiKey, ApiKeyVerifyError> {
        match self {
            Self::Clerk(adapter) => adapter.verify_api_key(presented).await,
            Self::Rauthy(adapter) => adapter.verify_api_key(presented).await,
            Self::Unconfigured(absent) => absent.verify_api_key(presented).await,
        }
    }
}

impl TenantKeys for ApiKeysBackend {
    async fn mint(
        &self,
        request: &MintRequest<'_>,
        now: Timestamp,
    ) -> afd_tenant::Result<Revealed> {
        match self {
            Self::Clerk(adapter) => adapter.mint(request, now).await,
            Self::Rauthy(adapter) => adapter.mint(request, now).await,
            Self::Unconfigured(_) => Err(tenant_error::provider_unavailable()),
        }
    }

    async fn list(
        &self,
        subject: &Subject,
        page: &Page<ApiKeySort>,
    ) -> afd_tenant::Result<Listing> {
        match self {
            Self::Clerk(adapter) => adapter.list(subject, page).await,
            Self::Rauthy(adapter) => adapter.list(subject, page).await,
            Self::Unconfigured(_) => Err(tenant_error::provider_unavailable()),
        }
    }

    async fn revoke(
        &self,
        subject: &Subject,
        key: KeyId<'_>,
        intent: Deactivation,
    ) -> afd_tenant::Result<Revoked> {
        match self {
            Self::Clerk(adapter) => adapter.revoke(subject, key, intent).await,
            Self::Rauthy(adapter) => adapter.revoke(subject, key, intent).await,
            Self::Unconfigured(_) => Err(tenant_error::provider_unavailable()),
        }
    }

    async fn delete(&self, subject: &Subject, key: KeyId<'_>) -> afd_tenant::Result<()> {
        match self {
            Self::Clerk(adapter) => adapter.delete(subject, key).await,
            Self::Rauthy(adapter) => adapter.delete(subject, key).await,
            Self::Unconfigured(_) => Err(tenant_error::provider_unavailable()),
        }
    }
}
