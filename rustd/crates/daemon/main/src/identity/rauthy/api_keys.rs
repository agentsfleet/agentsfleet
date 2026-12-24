//! Self-hosted Rauthy API-key adapter (`ApiKeyVerifier` + `TenantKeys`) backed
//! by `afd_tenant::apikey::PostgresApiKeys` (`identity.api_keys`).

use std::sync::Arc;

use af_core::paging::Page;
use af_crypto::entropy::Entropy;
use afd_api_tenant::services::TenantKeys;
use afd_auth::api_key::{ApiKeyVerifier, ApiKeyVerifyError, VerifiedApiKey};
use afd_auth::credential::Presented;
use afd_auth::principal::Subject;
use afd_db::Db;
use afd_tenant::apikey::{
    ApiKeySort, Deactivation, KeyId, Listing, MintRequest, PostgresApiKeys, Revealed, Revoked,
};
use jiff::Timestamp;

/// Rauthy-mode user API-key backend storing SHA-256 digests in `identity.api_keys`.
#[derive(Debug, Clone)]
pub struct RauthyApiKeys(Arc<PostgresApiKeys>);

impl RauthyApiKeys {
    /// Binds Rauthy-mode API-key storage to Postgres and host entropy.
    #[must_use]
    pub fn new(database: Db, entropy: Entropy) -> Self {
        Self(Arc::new(PostgresApiKeys::new(database, entropy)))
    }
}

impl ApiKeyVerifier for RauthyApiKeys {
    async fn verify_api_key(
        &self,
        presented: &Presented,
    ) -> Result<VerifiedApiKey, ApiKeyVerifyError> {
        self.0.verify_api_key(presented).await
    }
}

impl TenantKeys for RauthyApiKeys {
    async fn mint(
        &self,
        request: &MintRequest<'_>,
        now: Timestamp,
    ) -> afd_tenant::Result<Revealed> {
        self.0.mint(request, now).await
    }

    async fn list(
        &self,
        subject: &Subject,
        page: &Page<ApiKeySort>,
    ) -> afd_tenant::Result<Listing> {
        self.0.list(subject, page).await
    }

    async fn revoke(
        &self,
        subject: &Subject,
        key: KeyId<'_>,
        _intent: Deactivation,
    ) -> afd_tenant::Result<Revoked> {
        self.0.revoke(subject, key).await
    }

    async fn delete(&self, subject: &Subject, key: KeyId<'_>) -> afd_tenant::Result<()> {
        self.0.delete(subject, key).await
    }
}
