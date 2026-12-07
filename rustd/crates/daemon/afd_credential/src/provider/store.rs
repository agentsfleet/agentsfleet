//! The store provider resolution reads through: one pool and the vault that opens its rows.
//!
//! Same shape as [`afd_billing::Accounts`] and [`crate::run::Runs`], for
//! the same reason: the pool is OWNED here and [`Providers::pool`] is
//! `pub(crate)`, so nothing outside this crate can run a statement that is not
//! in [`crate::sql::provider`], and the side-by-side parity read of that module
//! stays meaningful (Invariant 5).

use std::sync::Arc;

use af_crypto::entropy::Entropy;
use af_crypto::secret::Kek;
use afd_db::Db;

use afd_vault::Vault;

/// Reads that resolve a tenant's provider, over the api-role pool.
///
/// Cheap to clone: `Db` is a handle over an `Arc`-backed pool and the key is
/// behind an `Arc`, so every clone shares one connection set and one key.
///
/// No queue. RESOLUTION is Postgres and arithmetic — it mints no identifier
/// and publishes nothing — which is what lets the whole interpretation half be
/// proven with neither datastore in the picture. Activation is the one verb
/// here that mints, and it carries the entropy for exactly that.
#[derive(Debug, Clone)]
pub struct Providers {
    database: Db,
    vault: Vault,
    entropy: Entropy,
    /// The platform default's resolution, shared by every clone.
    platform_keys: super::cache::PlatformKeys,
}

impl Providers {
    /// A store reading through `database`, opening envelopes under `kek`.
    ///
    /// Entropy because activation MINTS: the registry entry it guarantees
    /// carries a fresh identifier, and it is drawn here rather than by the
    /// database so the id is a uuidv7 the schema's own check accepts.
    #[must_use]
    pub fn new(database: Db, kek: Arc<Kek>, entropy: Entropy) -> Self {
        Self {
            vault: Vault::new(database.clone(), kek, entropy.clone()),
            database,
            entropy,
            platform_keys: super::cache::PlatformKeys::default(),
        }
    }

    /// This store holding a platform resolution no longer than `ceiling`.
    #[must_use]
    pub fn with_platform_key_ttl(mut self, ceiling: std::time::Duration) -> Self {
        self.platform_keys = self.platform_keys.with_ceiling(ceiling);
        self
    }

    /// This store holding at most `capacity` platform resolutions, each no
    /// longer than `ceiling`.
    #[must_use]
    pub fn with_platform_key_cache(mut self, capacity: u64, ceiling: std::time::Duration) -> Self {
        self.platform_keys = super::cache::PlatformKeys::with_capacity(
            Arc::new(af_core::clock::SystemClock),
            capacity,
        )
        .with_ceiling(ceiling);
        self
    }

    /// This store with its platform key cache telling time by `clock`, so a
    /// test can move the price window and the time limit without waiting.
    #[cfg(any(test, feature = "test-util"))]
    #[must_use]
    pub fn with_platform_clock(mut self, clock: Arc<dyn af_core::clock::Clock>) -> Self {
        self.platform_keys = super::cache::PlatformKeys::new(clock);
        self
    }

    /// The platform resolutions this replica holds, by witness.
    pub(crate) const fn platform_keys(&self) -> &super::cache::PlatformKeys {
        &self.platform_keys
    }

    /// The source a minted registry-entry identifier is drawn from.
    pub(crate) const fn entropy(&self) -> &Entropy {
        &self.entropy
    }

    /// The pool these reads run through, for the sibling modules that add
    /// verbs to [`Providers`] in their own files.
    pub(crate) const fn pool(&self) -> &Db {
        &self.database
    }

    /// The vault a resolved credential is opened out of.
    pub(crate) const fn vault(&self) -> &Vault {
        &self.vault
    }
}
