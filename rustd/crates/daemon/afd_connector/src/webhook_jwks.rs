//! Cached regional JWKS fetching for RS256-signed provider webhooks (`Zoho Desk`).
//!
//! Reuses [`afd_identity::JwkKeySet`] for RSA modulus checks and JWK
//! decoding and [`moka::future::Cache`] for bounded TTL caching, keeping the
//! transport behind [`WebhookJwks`] so unit and integration suites run offline.

use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use afd_identity::JwkKeySet;
use moka::future::Cache;

use crate::endpoint;

/// Cache TTL for regional provider JWKS documents; matches `afd_identity`'s
/// 6-hour key-set lifetime while allowing on-demand refresh on `kid` miss.
const JWKS_TTL: Duration = Duration::from_hours(6);

/// Upper bound on cached regional JWKS origins (7 Zoho Desk data centres + headroom).
const MAX_JWKS_ORIGINS: u64 = 16;

/// Bounded transport timeout for a webhook JWKS fetch so an unresponsive vendor
/// endpoint cannot stall webhook verification threads.
const JWKS_FETCH_TIMEOUT: Duration = Duration::from_secs(4);

/// Maximum JWKS body accepted (256 KiB), matching `afd_identity::jwks::http`.
const MAX_JWKS_BYTES: usize = 256 * 1024;

/// Boxed future returned by [`WebhookJwks::fetch`].
pub type JwksFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Resolves a provider's published RS256 key set for a canonical HTTPS URL.
pub trait WebhookJwks: fmt::Debug + Send + Sync {
    /// Returns the parsed key set for `url`, refreshing from upstream when
    /// `force_refresh` is true (e.g. after a `kid` cache miss).
    fn fetch<'a>(
        &'a self,
        url: &'a str,
        force_refresh: bool,
    ) -> JwksFuture<'a, Option<Arc<JwkKeySet>>>;
}

/// Production JWKS fetcher backed by `reqwest::Client` and a bounded `moka` cache.
pub struct HttpWebhookJwks {
    client: reqwest::Client,
    pinned: Option<String>,
    cache: Cache<String, Arc<JwkKeySet>>,
}

impl fmt::Debug for HttpWebhookJwks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpWebhookJwks")
            .field("pinned", &self.pinned.is_some())
            .finish_non_exhaustive()
    }
}

impl HttpWebhookJwks {
    /// Builds a cached fetcher over `client` with optional loopback pin for tests.
    #[must_use]
    pub fn new(client: reqwest::Client, pinned: Option<String>) -> Self {
        let cache = Cache::builder()
            .max_capacity(MAX_JWKS_ORIGINS)
            .time_to_live(JWKS_TTL)
            .build();
        Self {
            client,
            pinned,
            cache,
        }
    }

    async fn fetch_live(&self, url: &str) -> Option<Arc<JwkKeySet>> {
        let Some(target) = endpoint::redirected(url, self.pinned.as_deref()) else {
            tracing::warn!(event = "webhook_jwks_invalid_url");
            return None;
        };
        let response = match self
            .client
            .get(target)
            .timeout(JWKS_FETCH_TIMEOUT)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
        {
            Ok(resp) => resp,
            Err(_transport) => {
                tracing::warn!(event = "webhook_jwks_fetch_failed", reason = "transport");
                return None;
            }
        };
        if !response.status().is_success() {
            let status = response.status().as_u16();
            tracing::warn!(event = "webhook_jwks_fetch_failed", status);
            return None;
        }
        let body = match response.bytes().await {
            Ok(bytes) if bytes.len() <= MAX_JWKS_BYTES => bytes,
            _ => {
                tracing::warn!(event = "webhook_jwks_fetch_failed", reason = "body");
                return None;
            }
        };
        let Ok(parsed) = JwkKeySet::parse(&body) else {
            tracing::warn!(event = "webhook_jwks_fetch_failed", reason = "parse");
            return None;
        };
        Some(Arc::new(parsed))
    }
}

impl WebhookJwks for HttpWebhookJwks {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
        force_refresh: bool,
    ) -> JwksFuture<'a, Option<Arc<JwkKeySet>>> {
        Box::pin(async move {
            if force_refresh {
                self.cache.invalidate(url).await;
            } else if let Some(cached) = self.cache.get(url).await {
                return Some(cached);
            }
            let fresh = self.fetch_live(url).await?;
            self.cache.insert(url.to_owned(), Arc::clone(&fresh)).await;
            Some(fresh)
        })
    }
}

#[cfg(test)]
#[path = "webhook_jwks_tests.rs"]
mod tests;
