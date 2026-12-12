//! Live capability claims with bounded freshness and outage tolerance.
//!
//! Fresh answers avoid provider calls for sixty seconds. A separate stale
//! cache retains the last confirmed answer for at most fifteen minutes, so
//! failed or cancelled refreshes cannot consume the outage fallback.
//!
//! Moka coalesces provider calls per subject. Its atomic entry operation removes
//! only answers still stale when examined, so a queued caller cannot invalidate
//! a refresh that another request just published. An unknown subject clears the
//! stale claim inside that same provider flight before any caller is answered.
//!
//! Both windows use the injected clock. Moka's TTL is a reclamation backstop;
//! serving an answer always checks when the provider actually confirmed it.

use crate::error::{ClaimUnavailable, Result};
use moka::ops::compute::Op;
use std::sync::Arc;
use std::time::Duration;

use af_core::clock::{Clock, after};
use afd_auth::capability::CapabilitySource;
use afd_auth::error::Unavailable;
use afd_auth::principal::Subject;
use afd_auth::scope::{ScopeSet, parse_claim};
use jiff::Timestamp;

/// How long a fetched claim is served without asking again.
pub const DEFAULT_TTL: Duration = Duration::from_mins(1);

/// How long a claim may be served after the provider stops answering.
///
/// Past this a claim could contradict a revocation nobody can confirm, so the
/// answer becomes an outage.
pub const DEFAULT_STALE_CEILING: Duration = Duration::from_mins(15);

/// Distinct subjects held at once.
///
/// Far above any real operator count. At this bound the cache evicts its
/// coldest entry rather than dropping everything.
pub const MAX_CACHED_SUBJECTS: u64 = 4096;

/// Reads a capability claim for a subject from the identity provider.
///
/// The network seam under [`ProviderCapabilities`], separate so the cache's
/// three windows are provable without a provider. `crate::provider` holds the
/// implementation that asks the real one.
pub trait ClaimSource: Send + Sync + std::fmt::Debug + 'static {
    /// Reads the space-delimited claim the provider holds for `subject`.
    ///
    /// # Errors
    /// [`ClaimUnavailable::Unreachable`] when the provider could not be asked,
    /// and [`ClaimUnavailable::UnknownSubject`] when it answered that it does
    /// not know them — which is an ANSWER, and the caller turns it into the
    /// empty set rather than an outage.
    fn claim(
        &self,
        subject: &Subject,
    ) -> impl Future<Output = Result<String, ClaimUnavailable>> + Send;
}

/// One cached answer, tagged with the invalidation epoch read before the fetch.
#[derive(Debug, Clone, Copy)]
struct Cached {
    scopes: ScopeSet,
    fetched_at: Timestamp,
    epoch: u64,
}

/// Internal fetch refusal separating provider failures from concurrent eviction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FetchError {
    Source(ClaimUnavailable),
    Evicted,
}

/// Live capabilities, cached against the provider.
#[derive(Debug)]
pub struct ProviderCapabilities<S> {
    source: Arc<S>,
    clock: Arc<dyn Clock>,
    cache: moka::future::Cache<Box<str>, Cached>,
    stale: moka::future::Cache<Box<str>, Cached>,
    evictions: moka::future::Cache<Box<str>, u64>,
    ttl: Duration,
    ceiling: Duration,
}

// Hand-written rather than derived, and the difference is load-bearing.
// `#[derive(Clone)]` would add an `S: Clone` bound that the fields do not need
// — the source is behind an `Arc` — so a perfectly shareable resolver over a
// non-cloneable claim source would fail to clone for a reason nothing in the
// struct explains. Every field here is a handle, and a clone shares the CACHE
// rather than duplicating it, which is the property that makes handing one to
// each credential plane correct.
impl<S> Clone for ProviderCapabilities<S> {
    fn clone(&self) -> Self {
        Self {
            source: Arc::clone(&self.source),
            clock: Arc::clone(&self.clock),
            cache: self.cache.clone(),
            stale: self.stale.clone(),
            evictions: self.evictions.clone(),
            ttl: self.ttl,
            ceiling: self.ceiling,
        }
    }
}

impl<S: ClaimSource> ProviderCapabilities<S> {
    /// Builds a resolver with the documented windows.
    #[must_use]
    pub fn new(source: S, clock: Arc<dyn Clock>) -> Self {
        Self::with_windows(source, clock, DEFAULT_TTL, DEFAULT_STALE_CEILING)
    }

    /// Builds a resolver with explicit windows, for tests and for an operator
    /// who has a reason.
    #[must_use]
    pub fn with_windows(
        source: S,
        clock: Arc<dyn Clock>,
        ttl: Duration,
        ceiling: Duration,
    ) -> Self {
        let cache = || {
            moka::future::Cache::builder()
                .max_capacity(MAX_CACHED_SUBJECTS)
                .time_to_live(ceiling)
                .build()
        };
        Self {
            source: Arc::new(source),
            clock,
            cache: cache(),
            stale: cache(),
            evictions: moka::future::Cache::builder()
                .max_capacity(MAX_CACHED_SUBJECTS)
                .time_to_live(ceiling)
                .build(),
            ttl,
            ceiling,
        }
    }

    /// The claim source, for a test to count provider calls against.
    #[must_use]
    pub fn source(&self) -> &S {
        &self.source
    }

    /// Immediately removes fresh and stale capability entries for `subject`.
    pub async fn evict(&self, subject: &Subject) {
        let key: Box<str> = subject.as_str().into();
        self.evictions
            .entry(key.clone())
            .and_compute_with(async |entry| {
                let next = entry.map_or(1, |held| held.into_value().saturating_add(1));
                Op::Put(next)
            })
            .await;
        self.cache.invalidate(&key).await;
        self.stale.invalidate(&key).await;
    }

    async fn current_epoch(&self, key: &str) -> u64 {
        self.evictions.get(key).await.unwrap_or(0)
    }

    /// Resolves `subject`, asking the provider only when it must.
    async fn resolve(&self, subject: &Subject) -> Result<ScopeSet, Unavailable> {
        let key: Box<str> = subject.as_str().into();
        // At most two attempts: if a concurrent `evict` invalidates a coalesced
        // fetch, retry once against the provider (never falling back to stale).
        for _ in 0..2 {
            let epoch = self.current_epoch(&key).await;
            if let Some(entry) = self.cache.get(&key).await
                && entry.epoch == epoch
                && self.within(entry, self.ttl)
            {
                return Ok(entry.scopes);
            }

            self.cache
                .entry(key.clone())
                .and_compute_with(async move |entry| {
                    let expired = entry.is_some_and(|held| {
                        let value = *held.value();
                        value.epoch != epoch || !self.within(value, self.ttl)
                    });
                    if expired { Op::Remove } else { Op::Nop }
                })
                .await;

            let fetched = self
                .cache
                .try_get_with(key.clone(), self.fetch(subject, key.as_ref(), epoch))
                .await;

            match fetched {
                Ok(entry) if self.current_epoch(&key).await == entry.epoch => {
                    return Ok(entry.scopes);
                }
                Ok(_) => {
                    self.cache.invalidate(&key).await;
                    self.stale.invalidate(&key).await;
                }
                Err(err) => match *err {
                    FetchError::Source(ClaimUnavailable::UnknownSubject) => {
                        let (event, message) = (
                            &"scopes_subject_unknown_to_provider",
                            format_args!("resolving to no capabilities"),
                        );
                        tracing::warn!(message, event);
                        return Ok(ScopeSet::EMPTY);
                    }
                    FetchError::Source(ClaimUnavailable::Unreachable) => {
                        let stale_epoch = self.current_epoch(&key).await;
                        return self.serve_stale_or_refuse(
                            subject,
                            self.stale.get(&key).await,
                            stale_epoch,
                        );
                    }
                    FetchError::Evicted => {}
                },
            }
        }
        tracing::warn!(event = "scopes_eviction_retry_exhausted");
        Err(Unavailable)
    }

    async fn fetch(&self, subject: &Subject, key: &str, epoch: u64) -> Result<Cached, FetchError> {
        match self.source.claim(subject).await {
            Ok(claim) => {
                if self.current_epoch(key).await != epoch {
                    return Err(FetchError::Evicted);
                }
                let entry = Cached {
                    scopes: parse_claim(&claim),
                    fetched_at: self.clock.now(),
                    epoch,
                };
                self.stale.insert(key.into(), entry).await;
                if self.current_epoch(key).await != epoch {
                    self.stale.invalidate(key).await;
                    return Err(FetchError::Evicted);
                }
                Ok(entry)
            }
            Err(ClaimUnavailable::UnknownSubject) => {
                self.stale.invalidate(key).await;
                Err(FetchError::Source(ClaimUnavailable::UnknownSubject))
            }
            Err(error) => Err(FetchError::Source(error)),
        }
    }

    /// The outage path: a warm-enough entry, or a refusal.
    fn serve_stale_or_refuse(
        &self,
        subject: &Subject,
        held: Option<Cached>,
        expected_epoch: u64,
    ) -> Result<ScopeSet, Unavailable> {
        let Some(entry) =
            held.filter(|entry| entry.epoch == expected_epoch && self.within(*entry, self.ceiling))
        else {
            let subject = subject.as_str().to_owned();
            {
                let (event, message) = (
                    &"scopes_unavailable",
                    format_args!("no warm entry and the provider is unreachable"),
                );
                tracing::error!(message, subject, event);
            };
            return Err(Unavailable);
        };
        let subject = subject.as_str().to_owned();
        let ceiling_secs = self.ceiling.as_secs();
        {
            let (event, message) = (
                &"scopes_served_stale",
                format_args!("the provider is unreachable and the entry is within the ceiling"),
            );
            tracing::warn!(message, subject, ceiling_secs, event);
        };
        Ok(entry.scopes)
    }

    /// Whether `entry` is no older than `span`, by the injected clock.
    fn within(&self, entry: Cached, span: Duration) -> bool {
        self.clock.now() <= after(entry.fetched_at, span)
    }
}

impl<S: ClaimSource> CapabilitySource for ProviderCapabilities<S> {
    fn capabilities(
        &self,
        subject: &Subject,
    ) -> impl Future<Output = Result<ScopeSet, Unavailable>> + Send {
        let subject = subject.clone();
        async move { self.resolve(&subject).await }
    }
}
