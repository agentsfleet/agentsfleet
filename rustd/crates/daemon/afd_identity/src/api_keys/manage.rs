//! Clerk Backend API (`v1/api_keys`) lifecycle operations (`list`, `create`, `revoke`, `delete`).

use afd_auth::principal::Subject;
use jiff::Timestamp;

use crate::error::{ApiKeyStoreError, Result};

use super::wire::{
    ClerkApiKeyDto, ClerkApiKeyListDto, create_api_key_body, decode_created, is_duplicate_error,
    ms_to_timestamp, revoke_api_key_body, to_summary,
};
use super::{ClerkApiKeys, CreatedProviderApiKey, ProviderApiKey};

const PAGE_LIMIT: usize = 100;
const MAX_LIST_PAGES: usize = 20;
const CLERK_API_KEY_TYPE: &str = "api_key";
const REVOKE_REASON: &str = "revoked_by_owner";

fn log_status_unavailable(op: &'static str, status: u16) -> ApiKeyStoreError {
    let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
    tracing::warn!(
        op,
        status,
        error_code,
        event = "clerk_api_keys_status_unavailable"
    );
    ApiKeyStoreError::Unavailable
}

fn log_decode_unavailable(op: &'static str) -> ApiKeyStoreError {
    let error_code = af_core::error_code::AUTH_UNAVAILABLE.as_str();
    tracing::warn!(op, error_code, event = "clerk_api_keys_decode_unavailable");
    ApiKeyStoreError::Unavailable
}

impl ClerkApiKeys {
    /// Lists every API key (active and revoked) owned by `subject`.
    ///
    /// # Errors
    /// [`ApiKeyStoreError::Unavailable`] on network, status, or decode failure.
    pub async fn list(&self, subject: &Subject) -> Result<Vec<ProviderApiKey>, ApiKeyStoreError> {
        let mut all = Vec::new();
        for page in 0..MAX_LIST_PAGES {
            let mut url = self.endpoint.clone();
            let offset = (page * PAGE_LIMIT).to_string();
            let limit = PAGE_LIMIT.to_string();
            url.query_pairs_mut()
                .append_pair("subject", subject.as_str())
                .append_pair("include_invalid", "true")
                .append_pair("limit", &limit)
                .append_pair("offset", &offset);
            let (status, body) = self.send(self.client.get(url)).await?;
            if !(200..=299).contains(&status) {
                return Err(log_status_unavailable("list", status));
            }
            let dto: ClerkApiKeyListDto = af_core::json::object_from_slice(&body)
                .map_err(|_parse_err| log_decode_unavailable("list"))?;
            let page_len = dto.data.len();
            for item in dto.data {
                all.push(to_summary(item)?);
            }
            if page_len < PAGE_LIMIT || dto.total_count.is_some_and(|total| all.len() >= total) {
                break;
            }
        }
        Ok(all)
    }

    /// Creates a new Clerk API key for `subject`, rejecting duplicate names.
    ///
    /// # Errors
    /// [`ApiKeyStoreError::DuplicateName`] or [`ApiKeyStoreError::Unavailable`].
    pub async fn create(
        &self,
        subject: &Subject,
        name: &str,
    ) -> Result<CreatedProviderApiKey, ApiKeyStoreError> {
        let existing = self.list(subject).await?;
        if existing.iter().any(|k| k.name.as_ref() == name) {
            return Err(ApiKeyStoreError::DuplicateName);
        }
        let payload = create_api_key_body(CLERK_API_KEY_TYPE, subject.as_str(), name);
        let (status, body) = self.post_json(self.endpoint.clone(), payload).await?;
        if is_duplicate_error(status, &body) {
            return Err(ApiKeyStoreError::DuplicateName);
        }
        if !(200..=299).contains(&status) {
            return Err(log_status_unavailable("create", status));
        }
        decode_created(&body)
    }

    /// Revokes `key_id` after verifying `subject` owns it, then evicts cache.
    ///
    /// # Errors
    /// [`ApiKeyStoreError::NotFound`], [`ApiKeyStoreError::AlreadyRevoked`], or
    /// [`ApiKeyStoreError::Unavailable`].
    pub async fn revoke(
        &self,
        subject: &Subject,
        key_id: &str,
    ) -> Result<Timestamp, ApiKeyStoreError> {
        let current = self.fetch_owned(subject, key_id).await?;
        if current.revoked {
            return Err(ApiKeyStoreError::AlreadyRevoked);
        }
        let url = self
            .key_url(key_id, &["revoke"])
            .ok_or(ApiKeyStoreError::NotFound)?;
        let (status, body) = self
            .post_json(url, revoke_api_key_body(REVOKE_REASON))
            .await?;
        if status == 404 {
            return Err(ApiKeyStoreError::NotFound);
        }
        if !(200..=299).contains(&status) {
            return Err(log_status_unavailable("revoke", status));
        }
        self.evict_key(key_id);
        let updated: ClerkApiKeyDto = af_core::json::object_from_slice(&body)
            .map_err(|_parse_err| log_decode_unavailable("revoke"))?;
        let ms = updated.updated_at.unwrap_or(updated.created_at);
        ms_to_timestamp(ms).ok_or_else(|| log_decode_unavailable("revoke"))
    }

    /// Deletes a revoked `key_id` owned by `subject`, then evicts cache.
    ///
    /// # Errors
    /// [`ApiKeyStoreError::NotFound`], [`ApiKeyStoreError::StillActive`], or
    /// [`ApiKeyStoreError::Unavailable`].
    pub async fn delete(&self, subject: &Subject, key_id: &str) -> Result<(), ApiKeyStoreError> {
        let current = self.fetch_owned(subject, key_id).await?;
        if !current.revoked {
            return Err(ApiKeyStoreError::StillActive);
        }
        let url = self
            .key_url(key_id, &[])
            .ok_or(ApiKeyStoreError::NotFound)?;
        let (status, _body) = self.send(self.client.delete(url)).await?;
        if status == 404 {
            return Err(ApiKeyStoreError::NotFound);
        }
        if !(200..=299).contains(&status) {
            return Err(log_status_unavailable("delete", status));
        }
        self.evict_key(key_id);
        Ok(())
    }

    /// Fetches `key_id` and ensures its owner matches `subject`.
    async fn fetch_owned(
        &self,
        subject: &Subject,
        key_id: &str,
    ) -> Result<ClerkApiKeyDto, ApiKeyStoreError> {
        let url = self
            .key_url(key_id, &[])
            .ok_or(ApiKeyStoreError::NotFound)?;
        let (status, body) = self.send(self.client.get(url)).await?;
        if status == 404 {
            return Err(ApiKeyStoreError::NotFound);
        }
        if !(200..=299).contains(&status) {
            return Err(log_status_unavailable("fetch", status));
        }
        let dto: ClerkApiKeyDto = af_core::json::object_from_slice(&body)
            .map_err(|_parse_err| log_decode_unavailable("fetch"))?;
        if dto.subject != subject.as_str() {
            return Err(ApiKeyStoreError::NotFound);
        }
        Ok(dto)
    }
}
