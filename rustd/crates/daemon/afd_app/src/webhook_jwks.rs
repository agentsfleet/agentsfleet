//! Cached regional JWKS fetching for RS256-signed provider webhooks (`Zoho Desk`).
//!
//! Reuses [`afd_identity::JwkKeySet`] for RSA modulus checks and JWK decoding
//! and [`moka::future::Cache`] for bounded TTL caching. Mirrors
//! `afd_identity::jwks::cache::KeyCache`: single-flight per-origin locking, a
//! minimum 30-second refresh cooldown against forged-`kid` storms, and
//! retention of the last confirmed key set when a live refresh fails.

use std::fmt;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use afd_identity::JwkKeySet;
use moka::future::Cache;
use tokio::sync::Mutex;

use crate::endpoint;

/// Cache TTL for regional provider JWKS documents; matches `afd_identity`'s
/// 6-hour key-set lifetime (`afd_identity::jwks::cache::DEFAULT_TTL`).
// limit: CN02
const JWKS_TTL: Duration = Duration::from_hours(6);

/// Shortest interval between live refetches for the same JWKS origin; matches
/// `afd_identity::jwks::cache::REFRESH_MIN_INTERVAL` so forged `kid` floods
/// cannot storm upstream or evict a valid cached key set.
// limit: CN02
pub const JWKS_REFRESH_MIN_INTERVAL: Duration = Duration::from_secs(30);

/// Upper bound on cached regional JWKS origins (7 Zoho Desk data centres + headroom).
// not a limit: a sender pushed out has its keys fetched again
const MAX_JWKS_ORIGINS: u64 = 16;

/// Bounded transport timeout for a webhook JWKS fetch so an unresponsive vendor
/// endpoint cannot stall webhook verification threads.
// limit: CN02
const JWKS_FETCH_TIMEOUT: Duration = Duration::from_secs(4);

const _: () = assert!(
    JWKS_FETCH_TIMEOUT.as_secs() < JWKS_REFRESH_MIN_INTERVAL.as_secs()
        && JWKS_REFRESH_MIN_INTERVAL.as_secs() < JWKS_TTL.as_secs()
);

/// The most read of one JWKS body: the size of one small request.
// limit: AU05
const MAX_JWKS_BYTES: usize = 1024 * 1024;

/// Typed failure class returned when a webhook JWKS origin cannot be fetched or parsed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JwksFetchError {
    /// Target URL failed canonical URL validation or endpoint redirection.
    InvalidUrl,
    /// Network or timeout failure reaching the JWKS origin.
    Transport,
    /// JWKS origin answered with a non-success HTTP status.
    HttpStatus(u16),
    /// Response body exceeded [`MAX_JWKS_BYTES`] while streaming.
    BodyTooLarge,
    /// Response body was not a valid RS256 JWKS document with usable keys.
    InvalidKeySet,
}

impl fmt::Display for JwksFetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidUrl => f.write_str("invalid JWKS URL"),
            Self::Transport => f.write_str("JWKS transport error"),
            Self::HttpStatus(code) => write!(f, "JWKS upstream returned HTTP {code}"),
            Self::BodyTooLarge => f.write_str("JWKS response exceeded byte cap"),
            Self::InvalidKeySet => f.write_str("JWKS document failed parsing"),
        }
    }
}

impl std::error::Error for JwksFetchError {}

/// Boxed future returned by [`WebhookJwks::fetch`].
pub type JwksFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Resolves a provider's published RS256 key set for a canonical HTTPS URL.
pub trait WebhookJwks: fmt::Debug + Send + Sync {
    /// Returns the parsed key set for `url`, coalescing concurrent refreshes
    /// and enforcing a minimum refresh cooldown when `force_refresh` is true.
    fn fetch<'a>(
        &'a self,
        url: &'a str,
        force_refresh: bool,
    ) -> JwksFuture<'a, Result<Arc<JwkKeySet>, JwksFetchError>>;
}

#[derive(Default)]
struct FlightState {
    last_attempt: Option<Instant>,
    last_error: Option<JwksFetchError>,
}

/// Production JWKS fetcher backed by `reqwest::Client`, a bounded `moka` cache,
/// per-origin single-flight locks, and a refresh-attempt cooldown.
pub struct HttpWebhookJwks {
    client: reqwest::Client,
    pinned: Option<String>,
    refresh_min_interval: Duration,
    cache: Cache<String, Arc<JwkKeySet>>,
    flights: Cache<String, Arc<Mutex<FlightState>>>,
}

impl fmt::Debug for HttpWebhookJwks {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpWebhookJwks")
            .field("pinned", &self.pinned.is_some())
            .field("refresh_min_interval", &self.refresh_min_interval)
            .finish_non_exhaustive()
    }
}

impl HttpWebhookJwks {
    /// Builds a cached fetcher over `client` with optional loopback pin for tests.
    #[must_use]
    pub fn new(client: reqwest::Client, pinned: Option<String>) -> Self {
        Self::with_refresh_interval(client, pinned, JWKS_REFRESH_MIN_INTERVAL)
    }

    /// Builds a cached fetcher with an explicit minimum refresh cooldown.
    #[must_use]
    pub fn with_refresh_interval(
        client: reqwest::Client,
        pinned: Option<String>,
        refresh_min_interval: Duration,
    ) -> Self {
        let cache = Cache::builder()
            .max_capacity(MAX_JWKS_ORIGINS)
            .time_to_live(JWKS_TTL)
            .build();
        let flights = Cache::builder().max_capacity(MAX_JWKS_ORIGINS).build();
        Self {
            client,
            pinned,
            refresh_min_interval,
            cache,
            flights,
        }
    }

    async fn fetch_live(&self, url: &str) -> Result<Arc<JwkKeySet>, JwksFetchError> {
        let Some(target) = endpoint::redirected(url, self.pinned.as_deref()) else {
            let event = "webhook_jwks_invalid_url";
            tracing::warn!(event);
            return Err(JwksFetchError::InvalidUrl);
        };
        let response = self
            .client
            .get(target)
            .timeout(JWKS_FETCH_TIMEOUT)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|_transport| {
                let (event, reason) = ("webhook_jwks_fetch_failed", "transport");
                tracing::warn!(event, reason);
                JwksFetchError::Transport
            })?;
        if !response.status().is_success() {
            let status = response.status().as_u16();
            let event = "webhook_jwks_fetch_failed";
            tracing::warn!(event, status);
            return Err(JwksFetchError::HttpStatus(status));
        }
        let body = read_capped_body(response).await?;
        let parsed = JwkKeySet::parse(&body).map_err(|_parse| {
            let (event, reason) = ("webhook_jwks_fetch_failed", "parse");
            tracing::warn!(event, reason);
            JwksFetchError::InvalidKeySet
        })?;
        Ok(Arc::new(parsed))
    }
}

/// Streams a response body up to [`MAX_JWKS_BYTES`], refusing oversized bodies
/// before buffering them whole.
async fn read_capped_body(mut response: reqwest::Response) -> Result<Vec<u8>, JwksFetchError> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_read| {
        let (event, reason) = ("webhook_jwks_fetch_failed", "body");
        tracing::warn!(event, reason);
        JwksFetchError::Transport
    })? {
        if body.len().saturating_add(chunk.len()) > MAX_JWKS_BYTES {
            let (event, reason) = ("webhook_jwks_fetch_failed", "oversized");
            tracing::warn!(event, reason);
            return Err(JwksFetchError::BodyTooLarge);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

impl WebhookJwks for HttpWebhookJwks {
    fn fetch<'a>(
        &'a self,
        url: &'a str,
        force_refresh: bool,
    ) -> JwksFuture<'a, Result<Arc<JwkKeySet>, JwksFetchError>> {
        Box::pin(async move {
            if !force_refresh && let Some(cached) = self.cache.get(url).await {
                return Ok(cached);
            }
            let flight = self
                .flights
                .get_with(url.to_owned(), async {
                    Arc::new(Mutex::new(FlightState::default()))
                })
                .await;
            let mut state = flight.lock().await;
            let existing = self.cache.get(url).await;
            if !force_refresh && let Some(cached) = existing {
                return Ok(cached);
            }
            if state
                .last_attempt
                .is_some_and(|at| at.elapsed() < self.refresh_min_interval)
            {
                return existing
                    .ok_or_else(|| state.last_error.unwrap_or(JwksFetchError::Transport));
            }
            state.last_attempt = Some(Instant::now());
            match self.fetch_live(url).await {
                Ok(fresh) => {
                    state.last_error = None;
                    self.cache.insert(url.to_owned(), Arc::clone(&fresh)).await;
                    Ok(fresh)
                }
                Err(fault) => {
                    state.last_error = Some(fault);
                    existing.ok_or(fault)
                }
            }
        })
    }
}

#[cfg(test)]
#[path = "webhook_jwks_tests.rs"]
mod tests;
