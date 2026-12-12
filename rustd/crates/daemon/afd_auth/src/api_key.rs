//! Verifying a provider-issued API key (`ak_...`), behind a provider-agnostic seam.
//!
//! The daemon keeps zero API-key hashes in Postgres. An identity provider (such
//! as Clerk) owns key issuance, verification, and revocation; concrete adapters
//! live in `afd_identity` so this crate stays free of HTTP dependencies and
//! switching providers touches one trait implementation.

use crate::credential::Presented;
use crate::principal::Subject;

/// A live API key proven by the identity provider.
///
/// Only active, unrevoked, unexpired keys construct this value; revoked or
/// expired keys surface as [`ApiKeyVerifyError`] variants instead so no
/// caller can forget to check a liveness flag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedApiKey {
    /// The provider's opaque identifier for this key (e.g. `ak_...`).
    pub id: Box<str>,
    /// The identity-provider subject who owns this key.
    pub subject: Subject,
    /// Human-readable label assigned when the key was created.
    pub name: Box<str>,
}

/// Why an API key could not be authenticated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum ApiKeyVerifyError {
    /// The key is unknown or malformed.
    #[error("API key is invalid")]
    Invalid,
    /// The key was explicitly revoked.
    #[error("API key has been revoked")]
    Revoked,
    /// The key passed its expiration time.
    #[error("API key has expired")]
    Expired,
    /// The identity provider could not be reached or answered unexpectedly.
    #[error("API key verification service is unavailable")]
    Unavailable,
    /// No API key verification provider is configured.
    #[error("no API key verifier is configured")]
    NotConfigured,
}

/// Verifies a presented API key secret against an external identity provider.
pub trait ApiKeyVerifier: Send + Sync + std::fmt::Debug {
    /// Verifies `presented` and returns the live key's owner subject.
    ///
    /// # Errors
    /// [`ApiKeyVerifyError`] distinguishing invalid, revoked, expired,
    /// unavailable, and unconfigured outcomes.
    fn verify_api_key(
        &self,
        presented: &Presented,
    ) -> impl Future<Output = Result<VerifiedApiKey, ApiKeyVerifyError>> + Send;
}

impl<K: ApiKeyVerifier> ApiKeyVerifier for std::sync::Arc<K> {
    fn verify_api_key(
        &self,
        presented: &Presented,
    ) -> impl Future<Output = Result<VerifiedApiKey, ApiKeyVerifyError>> + Send {
        K::verify_api_key(self, presented)
    }
}

/// The API key verifier a deployment with no configured provider holds.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoApiKeyVerifier;

impl ApiKeyVerifier for NoApiKeyVerifier {
    fn verify_api_key(
        &self,
        _presented: &Presented,
    ) -> impl Future<Output = Result<VerifiedApiKey, ApiKeyVerifyError>> + Send {
        std::future::ready(Err(ApiKeyVerifyError::NotConfigured))
    }
}
