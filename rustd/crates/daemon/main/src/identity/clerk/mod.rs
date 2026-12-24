//! Hosted Clerk identity provider (`IDENTITY_PROVIDER=clerk`).

pub mod api_keys;
mod clients;

use std::time::Duration;

use af_core::id::Uuid7;
use af_core::paging::Page;
use afd_api_ingress::services::SignupMetadata;
use afd_api_tenant::services::TenantKeys;
use afd_auth::account::AccountResolver;
use afd_auth::api_key::{ApiKeyVerifier, ApiKeyVerifyError, NoApiKeyVerifier, VerifiedApiKey};
use afd_auth::capability::{CapabilitySource, NoCapabilitySource};
use afd_auth::credential::Presented;
use afd_auth::error::Unavailable;
use afd_auth::plane::Plane;
use afd_auth::principal::Subject;
use afd_auth::scope::ScopeSet;
use afd_auth::verifier::{NoVerifier, TokenVerifier, VerifiedClaims, VerifyError};
use afd_db::Db;
use afd_identity::{
    ApiKeyStoreError, ClaimUnavailable, ClerkApiKeys, HttpKeySet, JwksVerifier, MetadataUnwritten,
    ProviderCapabilities, ProviderClaims, ProviderMetadata,
};
use afd_state::Credentials;
use afd_tenant::apikey::{
    ApiKeySort, Deactivation, KeyId, Listing, MintRequest, Revealed, Revoked,
};
use afd_tenant::error as tenant_error;
use jiff::Timestamp;

pub use self::api_keys::ClerkApiKeyAdapter;
pub(crate) use self::clients::{build_api_keys, build_claims, build_metadata};
use self::clients::{open_api_keys, open_capabilities, open_sessions, open_writeback};
use super::IdentityService;
use super::oidc::{Timing, build_key_set};
use crate::preflight::{ClerkConfig, IdentityConfig};

/// Live hosted Clerk provider owning its account lookup, claims cache, JWKS
/// verifier, signup writeback, and API-key adapter.
#[derive(Debug)]
pub struct Clerk {
    accounts: Credentials,
    capabilities: Option<ProviderCapabilities<ProviderClaims>>,
    sessions: Option<JwksVerifier<HttpKeySet>>,
    signup_writeback: Option<ProviderMetadata>,
    api_keys: Option<ClerkApiKeyAdapter>,
}

impl Clerk {
    /// Constructs a live Clerk provider from validated preflight settings and
    /// the API Postgres pool.
    #[must_use]
    pub fn new(identity: &IdentityConfig, clerk: &ClerkConfig, timing: Timing, db: &Db) -> Self {
        Self::build_with(
            identity,
            clerk,
            timing,
            db,
            |id, cfg| build_claims(id, cfg, timing.provider_timeout),
            build_key_set,
            |id, cfg| build_metadata(id, cfg, timing.provider_timeout),
            |id, cfg| build_api_keys(id, cfg, timing.provider_timeout),
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal constructor allowing tests to fault each Clerk HTTP client independently"
    )]
    pub(super) fn build_with<C, K, M, A>(
        identity: &IdentityConfig,
        clerk: &ClerkConfig,
        timing: Timing,
        db: &Db,
        claim_builder: C,
        key_set_builder: K,
        metadata_builder: M,
        api_key_builder: A,
    ) -> Self
    where
        C: FnOnce(&IdentityConfig, &ClerkConfig) -> Result<ProviderClaims, ClaimUnavailable>,
        K: FnOnce(&IdentityConfig, String, Duration) -> Result<HttpKeySet, VerifyError>,
        M: FnOnce(&IdentityConfig, &ClerkConfig) -> Result<ProviderMetadata, MetadataUnwritten>,
        A: FnOnce(&IdentityConfig, &ClerkConfig) -> Result<ClerkApiKeys, ApiKeyStoreError>,
    {
        Self {
            accounts: Credentials::new(db.clone()),
            capabilities: open_capabilities(identity, clerk, claim_builder),
            sessions: open_sessions(identity, timing, key_set_builder),
            signup_writeback: open_writeback(identity, clerk, metadata_builder),
            api_keys: open_api_keys(identity, clerk, api_key_builder),
        }
    }

    /// Whether the capability seam built cleanly (used by unit degradation tests).
    #[cfg(test)]
    pub(super) const fn has_capabilities(&self) -> bool {
        self.capabilities.is_some()
    }

    /// Whether the JWKS session verifier built cleanly.
    #[cfg(test)]
    pub(super) const fn has_sessions(&self) -> bool {
        self.sessions.is_some()
    }

    /// Whether the signup metadata writeback client built cleanly.
    #[cfg(test)]
    pub(super) const fn has_writeback(&self) -> bool {
        self.signup_writeback.is_some()
    }

    /// Whether the API-key client built cleanly.
    #[cfg(test)]
    pub(super) const fn has_api_keys(&self) -> bool {
        self.api_keys.is_some()
    }
}

impl AccountResolver for Clerk {
    async fn resolve_subject(&self, subject: &Subject) -> Result<Option<Uuid7>, Unavailable> {
        self.accounts.resolve_subject(subject).await
    }
}

impl CapabilitySource for Clerk {
    async fn capabilities(&self, subject: &Subject) -> Result<ScopeSet, Unavailable> {
        match &self.capabilities {
            Some(provider) => provider.capabilities(subject).await,
            None => NoCapabilitySource.capabilities(subject).await,
        }
    }
}

impl TokenVerifier for Clerk {
    async fn verify(
        &self,
        plane: Plane,
        presented: &Presented,
    ) -> Result<VerifiedClaims, VerifyError> {
        match &self.sessions {
            Some(verifier) => verifier.verify(plane, presented).await,
            None => NoVerifier.verify(plane, presented).await,
        }
    }
}

impl ApiKeyVerifier for Clerk {
    async fn verify_api_key(
        &self,
        presented: &Presented,
    ) -> Result<VerifiedApiKey, ApiKeyVerifyError> {
        match &self.api_keys {
            Some(adapter) => adapter.verify_api_key(presented).await,
            None => NoApiKeyVerifier.verify_api_key(presented).await,
        }
    }
}

impl TenantKeys for Clerk {
    async fn mint(
        &self,
        request: &MintRequest<'_>,
        now: Timestamp,
    ) -> afd_tenant::Result<Revealed> {
        match &self.api_keys {
            Some(adapter) => adapter.mint(request, now).await,
            None => Err(tenant_error::provider_unavailable()),
        }
    }

    async fn list(
        &self,
        subject: &Subject,
        page: &Page<ApiKeySort>,
    ) -> afd_tenant::Result<Listing> {
        match &self.api_keys {
            Some(adapter) => adapter.list(subject, page).await,
            None => Err(tenant_error::provider_unavailable()),
        }
    }

    async fn revoke(
        &self,
        subject: &Subject,
        key: KeyId<'_>,
        intent: Deactivation,
    ) -> afd_tenant::Result<Revoked> {
        match &self.api_keys {
            Some(adapter) => adapter.revoke(subject, key, intent).await,
            None => Err(tenant_error::provider_unavailable()),
        }
    }

    async fn delete(&self, subject: &Subject, key: KeyId<'_>) -> afd_tenant::Result<()> {
        match &self.api_keys {
            Some(adapter) => adapter.delete(subject, key).await,
            None => Err(tenant_error::provider_unavailable()),
        }
    }
}

impl SignupMetadata for Clerk {
    async fn write_signup(
        &self,
        subject: &Subject,
        tenant_id: &str,
        scopes: &str,
    ) -> Result<(), MetadataUnwritten> {
        match &self.signup_writeback {
            Some(provider) => provider.write_signup(subject, tenant_id, scopes).await,
            None => Err(MetadataUnwritten::Unreachable),
        }
    }
}

impl IdentityService for Clerk {
    fn is_configured(&self) -> bool {
        self.capabilities.is_some()
    }

    async fn evict_subject(&self, subject: &Subject) {
        if let Some(capabilities) = &self.capabilities {
            capabilities.evict(subject).await;
        }
        if let Some(api_keys) = &self.api_keys {
            api_keys.evict_subject(subject);
        }
    }
}
