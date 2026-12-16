//! Clerk Backend API (`v1/api_keys`) adapter with bounded Moka verification cache.
//!
//! Postgres stores zero API-key hashes. Clerk owns issuance, verification,
//! revocation, and deletion behind [`afd_auth::api_key::ApiKeyVerifier`], and
//! this adapter caches only verified live keys in Moka (default 60 s TTL) keyed
//! by SHA-256 digest of the presented secret.

mod manage;
mod wire;

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use af_crypto::secret::SecretString;
use af_validate::not_relative;
use afd_auth::api_key::{ApiKeyVerifier, ApiKeyVerifyError, VerifiedApiKey};
use afd_auth::credential::Presented;
use afd_auth::directory::Digest;
use afd_auth::principal::Subject;
use jiff::Timestamp;
use reqwest::Url;
use tracing::Instrument as _;

use crate::capped::{CapBreak, read_capped};
pub use crate::error::ApiKeyStoreError;
use crate::error::Result;
use crate::provider::{JSON_MEDIA_TYPE, ProviderSecret};
use crate::transport::Transport;

use self::wire::{classify_verify_failure, decode_verified, verify_api_key_body};

/// Default TTL for cached live API-key verifications.
pub const DEFAULT_VERIFY_TTL: Duration = Duration::from_secs(60);

/// Maximum distinct live API keys cached in process memory.
pub const MAX_CACHED_KEYS: u64 = 10_000;

/// Response cap for Clerk API-key payloads (256 KiB covers a 100-item page).
const API_KEY_MAX_RESPONSE_BYTES: usize = 256 * 1024;
const INITIAL_BODY_BYTES: usize = 4 * 1024;

/// Metadata for a provider-owned API key (never carries the secret).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderApiKey {
    /// Clerk's opaque identifier (`ak_...`).
    pub id: Box<str>,
    /// Human-readable key label.
    pub name: Box<str>,
    /// Whether the key has been revoked.
    pub revoked: bool,
    /// When the key was created.
    pub created_at: Timestamp,
    /// When the key was revoked, if revoked.
    pub revoked_at: Option<Timestamp>,
}

/// A newly created provider API key, revealing the raw secret once.
pub struct CreatedProviderApiKey {
    /// Clerk's opaque identifier.
    pub id: Box<str>,
    /// Human-readable key label.
    pub name: Box<str>,
    /// One-time plaintext secret, zeroed on drop.
    pub secret: SecretString,
    /// When the key was created.
    pub created_at: Timestamp,
}

impl fmt::Debug for CreatedProviderApiKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("CreatedProviderApiKey")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("secret", &"<redacted>")
            .field("created_at", &self.created_at)
            .finish()
    }
}

/// Clerk Backend API client for API-key verification and lifecycle management.
#[derive(Clone)]
pub struct ClerkApiKeys {
    pub(super) client: reqwest::Client,
    pub(super) endpoint: Url,
    secret: ProviderSecret,
    cache: moka::future::Cache<Digest, VerifiedApiKey>,
    invalidation_epoch: Arc<AtomicU64>,
}

impl fmt::Debug for ClerkApiKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClerkApiKeys")
            .field("endpoint", &self.endpoint)
            .finish_non_exhaustive()
    }
}

impl ClerkApiKeys {
    /// Builds a Clerk API-keys adapter with the default 60 s verification cache.
    ///
    /// # Errors
    /// [`ApiKeyStoreError::Unavailable`] when `api_base` is not a valid base URL
    /// or the HTTP client cannot be constructed.
    pub fn new(
        api_base: &str,
        secret: ProviderSecret,
        timeout: Duration,
        transport: &Transport,
    ) -> Result<Self, ApiKeyStoreError> {
        Self::with_ttl(api_base, secret, timeout, transport, DEFAULT_VERIFY_TTL)
    }

    /// Builds a Clerk API-keys adapter with an explicit cache TTL.
    ///
    /// # Errors
    /// [`ApiKeyStoreError::Unavailable`] when `api_base` is invalid or the HTTP
    /// client fails to build.
    pub fn with_ttl(
        api_base: &str,
        secret: ProviderSecret,
        timeout: Duration,
        transport: &Transport,
        ttl: Duration,
    ) -> Result<Self, ApiKeyStoreError> {
        let trimmed = api_base.trim_end_matches('/');
        let endpoint = Url::parse(&format!("{trimmed}/api_keys"))
            .ok()
            .filter(|url| !url.cannot_be_a_base())
            .ok_or(ApiKeyStoreError::Unavailable)?;
        let client = transport
            .builder(timeout)
            .build()
            .map_err(|_build_err| ApiKeyStoreError::Unavailable)?;
        let cache = moka::future::Cache::builder()
            .max_capacity(MAX_CACHED_KEYS)
            .time_to_live(ttl)
            .support_invalidation_closures()
            .build();
        Ok(Self {
            client,
            endpoint,
            secret,
            cache,
            invalidation_epoch: Arc::new(AtomicU64::new(0)),
        })
    }

    /// Immediately evicts any cached verification matching `key_id`.
    pub fn evict_key(&self, key_id: &str) {
        self.invalidation_epoch.fetch_add(1, Ordering::SeqCst);
        let target = key_id.to_owned();
        if let Err(err) = self
            .cache
            .invalidate_entries_if(move |_digest, verified| verified.id.as_ref() == target)
        {
            let cause = err.to_string();
            tracing::warn!(cause, event = "clerk_api_keys_cache_evict_failed");
        }
    }

    /// Immediately evicts all cached API-key verifications belonging to `subject`.
    pub fn evict_subject(&self, subject: &Subject) {
        self.invalidation_epoch.fetch_add(1, Ordering::SeqCst);
        let target = subject.as_str().to_owned();
        if let Err(err) = self
            .cache
            .invalidate_entries_if(move |_digest, verified| verified.subject.as_str() == target)
        {
            let cause = err.to_string();
            tracing::warn!(cause, event = "clerk_api_keys_cache_evict_failed");
        }
    }

    /// Builds `{endpoint}/{key_id}/{tail...}` safely rejecting dot segments.
    pub(super) fn key_url(&self, key_id: &str, tail: &[&str]) -> Option<Url> {
        not_relative(key_id, &()).ok()?;
        let mut url = self.endpoint.clone();
        url.path_segments_mut()
            .ok()?
            .push(key_id)
            .extend(tail.iter().copied());
        Some(url)
    }

    /// Builds `{endpoint}/verify`.
    fn verify_url(&self) -> Option<Url> {
        let mut url = self.endpoint.clone();
        url.path_segments_mut().ok()?.push("verify");
        Some(url)
    }

    /// Sends an authenticated JSON POST to Clerk and reads a capped body.
    pub(super) async fn post_json(
        &self,
        url: Url,
        payload: String,
    ) -> Result<(u16, Vec<u8>), ApiKeyStoreError> {
        self.send(
            self.client
                .post(url)
                .header(reqwest::header::CONTENT_TYPE, JSON_MEDIA_TYPE)
                .body(payload),
        )
        .await
    }

    /// Sends an authenticated Clerk Backend API request and reads a capped body.
    pub(super) async fn send(
        &self,
        request: reqwest::RequestBuilder,
    ) -> Result<(u16, Vec<u8>), ApiKeyStoreError> {
        let response = request
            .bearer_auth(self.secret.expose())
            .header(reqwest::header::ACCEPT, JSON_MEDIA_TYPE)
            .send()
            .await
            .map_err(|failure| {
                let cause = failure.without_url().to_string();
                tracing::warn!(cause, event = "clerk_api_keys_request_failed");
                ApiKeyStoreError::Unavailable
            })?;
        let status = response.status().as_u16();
        let body = read_capped(response, API_KEY_MAX_RESPONSE_BYTES, INITIAL_BODY_BYTES)
            .await
            .inspect_err(|broke| {
                let reason = match broke {
                    CapBreak::TooLarge => "too_large",
                    CapBreak::Transport => "transport",
                };
                tracing::warn!(status, reason, event = "clerk_api_keys_body_read_failed");
            })
            .map_err(|_read_err| ApiKeyStoreError::Unavailable)?;
        Ok((status, body))
    }
    /// Confirms live status via Clerk's strongly-consistent `GET /v1/api_keys/{id}`
    /// on a verification cache miss so stale `POST /v1/api_keys/verify` edge
    /// answers cannot re-admit a revoked or deleted key.
    async fn confirm_live(&self, verified: &VerifiedApiKey) -> Result<(), ApiKeyVerifyError> {
        async {
            let url = self
                .key_url(verified.id.as_ref(), &[])
                .ok_or(ApiKeyVerifyError::Invalid)?;
            let (status, body) = self
                .send(self.client.get(url))
                .await
                .map_err(|_unavailable| ApiKeyVerifyError::Unavailable)?;
            if status == 404 {
                return Err(ApiKeyVerifyError::Invalid);
            }
            if !(200..=299).contains(&status) {
                tracing::warn!(status, event = "clerk_api_keys_confirm_unavailable");
                return Err(ApiKeyVerifyError::Unavailable);
            }
            let live = decode_verified(&body)?;
            if live.id != verified.id || live.subject != verified.subject {
                return Err(ApiKeyVerifyError::Invalid);
            }
            Ok(())
        }
        .instrument(tracing::info_span!(
            "auth.clerk.lookup",
            operation = "confirm_live"
        ))
        .await
    }
}

impl ApiKeyVerifier for ClerkApiKeys {
    async fn verify_api_key(
        &self,
        presented: &Presented,
    ) -> Result<VerifiedApiKey, ApiKeyVerifyError> {
        let span = tracing::info_span!("auth.api_key.verify", cache_hit = tracing::field::Empty);
        let record_span = span.clone();
        async move {
            let digest = Digest::of(presented);
            if let Some(hit) = self.cache.get(&digest).await {
                record_span.record("cache_hit", true);
                return Ok(hit);
            }
            record_span.record("cache_hit", false);
            let epoch = self.invalidation_epoch.load(Ordering::SeqCst);
            let url = self.verify_url().ok_or(ApiKeyVerifyError::Unavailable)?;
            let (status, body) = self
                .post_json(url, verify_api_key_body(presented.expose()))
                .instrument(tracing::info_span!(
                    "auth.clerk.lookup",
                    operation = "verify"
                ))
                .await
                .map_err(|_unavailable| ApiKeyVerifyError::Unavailable)?;
            if !(200..=299).contains(&status) {
                let err = classify_verify_failure(status, &body);
                if err == ApiKeyVerifyError::Unavailable {
                    tracing::warn!(status, event = "clerk_api_keys_verify_unavailable");
                }
                return Err(err);
            }
            let verified = decode_verified(&body)?;
            self.confirm_live(&verified).await?;
            if self.invalidation_epoch.load(Ordering::SeqCst) == epoch {
                self.cache.insert(digest.clone(), verified.clone()).await;
                if self.invalidation_epoch.load(Ordering::SeqCst) != epoch {
                    self.cache.invalidate(&digest).await;
                }
            }
            Ok(verified)
        }
        .instrument(span)
        .await
    }
}

#[cfg(test)]
mod tests;
