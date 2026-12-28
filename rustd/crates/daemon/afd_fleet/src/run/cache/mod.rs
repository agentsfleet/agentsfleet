//! Per-replica caches on the run path, each keyed by a version a statement
//! in the same pass read.
//!
//! # Why a version key, and never a time to live
//!
//! A price edit must reach the NEXT run on every replica. A cache that expired
//! on a timer would make that "some later run", with a window nobody can see.
//! Keyed by the catalogue version instead, a cached book can never answer for
//! a different catalogue: an edit moves the version, which misses. No signal
//! crosses between replicas, because none is needed.

use std::sync::Arc;

use af_observability::metrics::label::fleet::{CacheOutcome, RunCache};
use af_observability::producers::fleet::cache::looked_up;
use moka::future::Cache;
use moka::policy::EvictionPolicy;

use afd_billing::rates::Posture;

use crate::error::Result;
use crate::run::usage::Pricing;

/// The price books one replica holds: a host's renewal prices every run of
/// one model from one read, and the next tick reads none.
// limit: BL02
pub const PRICE_BOOK_CAPACITY: u64 = 1_024;

/// A model's price book, by the catalogue version it was read at: an edit
/// moves the version, so a cached book is never served past it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PriceKey {
    posture: &'static str,
    provider: String,
    model: String,
    catalogue_version: Option<i64>,
}

/// Price books by model and catalogue version.
#[derive(Debug, Clone)]
pub struct PriceBooks {
    entries: Cache<PriceKey, Arc<Pricing>>,
}

impl Default for PriceBooks {
    fn default() -> Self {
        Self::with_capacity(PRICE_BOOK_CAPACITY)
    }
}

impl PriceBooks {
    /// A cache holding at most `books` price books.
    #[must_use]
    pub fn with_capacity(books: u64) -> Self {
        Self {
            entries: Cache::builder()
                .max_capacity(books)
                .eviction_policy(EvictionPolicy::lru())
                .build(),
        }
    }

    /// The pricing for `posture`, `provider` and `model` at `catalogue_version`,
    /// read on a miss.
    ///
    /// A read that failed is not kept: it prices this pass with an empty book,
    /// logged as the per-run path logs it, and the next pass reads again. A
    /// book read is kept under the version asked for, even when it is empty:
    /// a model with no prices is an answer, and an edit moves the version.
    pub(crate) async fn get_or_load(
        &self,
        database: &afd_db::Db,
        posture: Posture,
        provider: &str,
        model: &str,
        catalogue_version: Option<i64>,
        label: &str,
    ) -> Arc<Pricing> {
        match self
            .try_get_or_load(database, posture, provider, model, catalogue_version)
            .await
        {
            Ok(pricing) => pricing,
            Err(_fault) => Arc::new(Pricing::load(database, posture, provider, model, label).await),
        }
    }

    /// Returns a cached pricing book without acquiring a database connection.
    ///
    /// Self-managed runs carry an empty book and never touch the catalogue, so
    /// they always resolve in memory. Platform runs return `Some` when the
    /// `(provider, model, catalogue_version)` key is already warm, and `None`
    /// on a cold miss so the caller can release any held transaction or
    /// connection before loading through [`Self::try_get_or_load`].
    pub(crate) async fn get_cached(
        &self,
        posture: Posture,
        provider: &str,
        model: &str,
        catalogue_version: Option<i64>,
    ) -> Option<Arc<Pricing>> {
        let key = price_key(posture, provider, model, catalogue_version);
        if posture == Posture::SelfManaged {
            let entry = Box::pin(
                self.entries
                    .entry(key)
                    .or_insert_with(async { Arc::new(Pricing::self_managed(provider, model)) }),
            )
            .await;
            let outcome = if entry.is_fresh() {
                CacheOutcome::Miss
            } else {
                CacheOutcome::Hit
            };
            looked_up(RunCache::PriceBook, outcome);
            return Some(entry.into_value());
        }
        let found = self.entries.get(&key).await?;
        looked_up(RunCache::PriceBook, CacheOutcome::Hit);
        Some(found)
    }

    /// The pricing for `posture`, `provider` and `model` at
    /// `catalogue_version`, or the fault that kept a missed book from being
    /// read, which is never kept: a caller with its own fault posture, the
    /// credit gate's, answers it.
    ///
    /// Concurrent misses on one key share one read: a replica's runners start
    /// together, and each would otherwise read the same book. The fault is
    /// shared the same way, so it comes back behind an `Arc`.
    ///
    /// # Errors
    /// A datastore that would not answer, or a catalogue row it cannot read.
    pub(crate) async fn try_get_or_load(
        &self,
        database: &afd_db::Db,
        posture: Posture,
        provider: &str,
        model: &str,
        catalogue_version: Option<i64>,
    ) -> Result<Arc<Pricing>, Arc<crate::Error>> {
        let key = price_key(posture, provider, model, catalogue_version);
        // Boxed: a cache future is large, and every run path awaits this.
        let looked_up_at = key.catalogue_version;
        let entry = Box::pin(self.entries.entry(key).or_try_insert_with(async {
            Pricing::try_load(database, posture, provider, model)
                .await
                .map(|pricing| Arc::new(pricing.looked_up_at(looked_up_at)))
        }))
        .await?;
        let outcome = if entry.is_fresh() {
            CacheOutcome::Miss
        } else {
            CacheOutcome::Hit
        };
        looked_up(RunCache::PriceBook, outcome);
        Ok(entry.into_value())
    }
}

fn price_key(
    posture: Posture,
    provider: &str,
    model: &str,
    catalogue_version: Option<i64>,
) -> PriceKey {
    PriceKey {
        posture: posture.as_str(),
        provider: provider.to_owned(),
        model: model.to_owned(),
        catalogue_version: catalogue_version.filter(|_| posture == Posture::Platform),
    }
}
