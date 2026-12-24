//! Clerk API-key adapter bridging `afd_identity::ClerkApiKeys` to
//! `ApiKeyVerifier` and `TenantKeys`.

use std::sync::Arc;

use af_core::paging::Page;
use afd_api_tenant::services::TenantKeys;
use afd_auth::api_key::{ApiKeyVerifier, ApiKeyVerifyError, VerifiedApiKey};
use afd_auth::credential::Presented;
use afd_auth::principal::Subject;
use afd_identity::{ApiKeyStoreError, ClerkApiKeys, ProviderApiKey};
use afd_tenant::apikey::{
    ApiKeySort, Deactivation, KeyId, KeyRow, Listing, MintRequest, Revealed, Revoked,
};
use afd_tenant::error as tenant_error;
use jiff::Timestamp;

/// Clerk-backed user API keys (`v1/api_keys`) with 60 s Moka verification cache.
#[derive(Debug, Clone)]
pub struct ClerkApiKeyAdapter(Arc<ClerkApiKeys>);

impl ClerkApiKeyAdapter {
    /// Wraps a constructed Clerk API-key client.
    #[must_use]
    pub fn new(client: ClerkApiKeys) -> Self {
        Self(Arc::new(client))
    }

    /// Immediately evicts all cached verifications belonging to `subject`.
    pub fn evict_subject(&self, subject: &Subject) {
        self.0.evict_subject(subject);
    }
}

impl ApiKeyVerifier for ClerkApiKeyAdapter {
    async fn verify_api_key(
        &self,
        presented: &Presented,
    ) -> Result<VerifiedApiKey, ApiKeyVerifyError> {
        self.0.verify_api_key(presented).await
    }
}

impl TenantKeys for ClerkApiKeyAdapter {
    async fn mint(
        &self,
        request: &MintRequest<'_>,
        _now: Timestamp,
    ) -> afd_tenant::Result<Revealed> {
        let created = self
            .0
            .create(request.subject, request.name.as_str())
            .await
            .map_err(map_store_error)?;
        Ok(Revealed {
            id: created.id.into_string(),
            name: created.name.into_string(),
            credential: created.secret,
            created_at: created.created_at,
        })
    }

    async fn list(
        &self,
        subject: &Subject,
        page: &Page<ApiKeySort>,
    ) -> afd_tenant::Result<Listing> {
        let items = self.0.list(subject).await.map_err(map_store_error)?;
        let rows = items.into_iter().map(into_row).collect();
        Listing::paginate(rows, page)
    }

    async fn revoke(
        &self,
        subject: &Subject,
        key: KeyId<'_>,
        _intent: Deactivation,
    ) -> afd_tenant::Result<Revoked> {
        let revoked_at = self
            .0
            .revoke(subject, key.as_str())
            .await
            .map_err(map_store_error)?;
        Ok(Revoked {
            id: key.as_str().to_owned(),
            revoked_at,
        })
    }

    async fn delete(&self, subject: &Subject, key: KeyId<'_>) -> afd_tenant::Result<()> {
        self.0
            .delete(subject, key.as_str())
            .await
            .map_err(map_store_error)
    }
}

fn into_row(item: ProviderApiKey) -> KeyRow {
    KeyRow {
        id: item.id.into_string(),
        name: item.name.into_string(),
        created_at: item.created_at,
        revoked_at: item.revoked_at,
    }
}

fn map_store_error(err: ApiKeyStoreError) -> afd_tenant::Error {
    match err {
        ApiKeyStoreError::DuplicateName => tenant_error::apikey_name_taken(),
        ApiKeyStoreError::NotFound => tenant_error::apikey_not_found(),
        ApiKeyStoreError::AlreadyRevoked => tenant_error::apikey_already_revoked(),
        ApiKeyStoreError::StillActive => tenant_error::apikey_must_revoke_first(),
        ApiKeyStoreError::Unavailable => tenant_error::provider_unavailable(),
    }
}
