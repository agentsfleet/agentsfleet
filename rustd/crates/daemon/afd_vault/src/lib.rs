//! A workspace's secrets: the sealed write, the list that never decrypts, and
//! the reference lock a delete is taken under.
//!
//! # Why this is its own crate
//!
//! Every sealing and opening of a `vault.secrets` envelope is this crate's. The
//! credential plane still locks a row for activation in a statement of its own,
//! and hands the envelope here to be opened. The workspace-ADMIN
//! plane seals, lists without a key and holds the lock a delete is taken under;
//! the RUNNER plane opens a credential a fleet declared, refuses to degrade a
//! row it cannot read, and rewrites a handle under its own row lock; a platform
//! bag is a typed document read on use (see [`bag`]). Different failure
//! policies over one table, each a function here rather than a second reader of
//! the table elsewhere.
//!
//! Two other homes were considered and are worse, for the reasons
//! `afd_fleet_lifecycle` already recorded. `afd_fleet` is thirty thousand
//! lines, so an edit to a projection would rebuild the whole runner plane.
//! `afd_state` is the credential directory the authentication path cannot
//! start without, and putting AES-GCM behind it would rebuild every login when
//! a `meta_*` column moved.
//!
//! # No ROUTE opens an envelope
//!
//! The workspace secret surface is four verbs — create, list, replace, delete —
//! and not one of them returns a stored value. A secret is write-only on that
//! surface, so no route opens an envelope, and spec Invariant 3's "list reads
//! perform zero decrypt calls" holds for every verb rather than for one.
//!
//! It is enforced twice over, independently:
//!
//! - [`Directory`] holds no key. `Envelope::open` takes a `&Kek`, so the read
//!   and delete half cannot decrypt — not "does not", cannot. A test proves it
//!   by listing a workspace's secrets through a `Directory` built in a process
//!   holding no key at all.
//! - [`sql::SELECT_SECRET_PROJECTIONS`] projects no ciphertext column, pinned
//!   by a unit test, so there is nothing to decrypt even if a key appeared.
//!
//! Both are structural rather than counted. A decrypt counter would prove what
//! happened on the run that was measured; a missing field proves what can
//! happen at all.
//!
//! The daemon's own readers do open envelopes: [`Vault::load`], [`Vault::find`],
//! [`Vault::load_many`], [`Vault::bag`], [`Vault::open_shared_on`] and
//! [`Vault::rewrite`]. None is on this surface: no route reaches them, and each
//! answers a name the daemon chose rather than a page. A signature check, for
//! one, needs the shared secret to compute a tag with. See [`load`] on exactly
//! which of the three guarantees above they touch, which is none of them.
//!
//! # What it does not contain
//!
//! No routing, no HTTP, no extractor. Whether a caller MAY act on a workspace
//! is decided at the edge, in `afd_api`, by a layer mounted from the route's own
//! template. This crate answers what a verb DOES once that decision is made —
//! and re-answers the narrower question of whether the SECRET is in that
//! workspace, in SQL, because that one it can enforce rather than trust.
#![cfg_attr(docsrs, feature(doc_auto_cfg))]
#![deny(unused_crate_dependencies)]
#![deny(clippy::self_named_module_files)]
// Named for the lint's benefit: the integration lane's runtime is a
// dev-dependency, and `unused_crate_dependencies` counts one against the LIB
// target unless the crate root says it knows about it.
#[cfg(test)]
use tokio as _;

// `error` is public because the router suites name `error::detail::*` — the
// sentence a refusal carries is a wire fact, and asserting on it beats
// respelling it. The other two are private modules whose worthwhile types are
// re-exported below, so the crate has one import path per name rather than two.
pub mod bag;
pub mod error;
mod load;
mod locked;
pub mod platform;
pub mod tenant;

mod classified;
#[cfg(test)]
mod classified_tests;
mod delete;
mod describe;
mod projection;
mod read;
mod secret;
#[cfg(test)]
mod secret_tests;
mod sql;
mod write;

use std::sync::Arc;

use af_crypto::entropy::Entropy;
use af_crypto::envelope::Sealer;
use af_crypto::secret::Kek;
use afd_db::Db;

pub use self::classified::{Classified, WIRE_KIND_UNPLACEABLE};
pub use self::delete::Deleted;
pub use self::describe::Descriptor;
pub use self::error::{Error, Result};
pub use self::load::OpenedSecret;
pub use self::locked::{Generation, Rewritten};
pub use self::projection::{Kind, OPENAI_COMPATIBLE_PROVIDER};
pub use self::read::SecretSummary;
pub use self::secret::{MAX_DATA_BYTES, SecretBody, SecretName};

/// The name of a workspace's checkpoint key.
///
/// One row per workspace, in the workspace's own vault. The daemon alone
/// writes it. The secret list shows it, and the tenant's secret routes refuse
/// to create, replace or delete it.
pub const CHECKPOINT_KEY_NAME: &str = "encryption-checkpoint";

/// The key-less half of the vault: what a workspace holds, and removing one.
///
/// Constructible on its own, and that is the point rather than a convenience.
/// A value of this type cannot decrypt anything, because opening an envelope
/// needs a [`Kek`] and there is no field here to hold one — so "the list
/// performs zero decrypts" is a property of the type a reader can check by
/// looking at it, not a property of a code path they would have to follow.
///
/// Cheap to clone: [`Db`] is a handle over an `Arc`-backed pool, so every clone
/// shares one connection set.
#[derive(Debug, Clone)]
pub struct Directory {
    database: Db,
}

impl Directory {
    /// A directory reading and deleting through `database`.
    #[must_use]
    pub const fn new(database: Db) -> Self {
        Self { database }
    }
}

/// The whole workspace secret surface: the sealing half over the key-less one.
///
/// # Why the Key Encryption Key is a field, and behind an `Arc`
///
/// A process-wide key set at boot and read back through a fallible accessor
/// would give every write path an error arm for a condition that can only
/// occur before the daemon serves traffic. Here it is a field: a [`Vault`]
/// cannot be constructed without one, so there is no "not yet resolved" state
/// and no arm to write.
///
/// `Arc` rather than a clone, because [`Kek`] is `Clone` and cloning it would
/// copy thirty-two bytes of key material into every request-path handle, each
/// zeroed at a different moment. Behind an `Arc` there is one copy, zeroed once
/// when the last handle drops.
#[derive(Debug, Clone)]
pub struct Vault {
    directory: Directory,
    activity_streams: Option<afd_turns::view::activity::Notices>,
    kek: Arc<Kek>,
    /// Draws the per-row Data Encryption Key and both nonces.
    sealer: Sealer,
    /// Draws the row identifier, which is not key material.
    ///
    /// Separate from [`Vault::sealer`] because `af_crypto` draws that
    /// distinction itself: `Sealer` takes key and nonce bytes where it uses
    /// them so a caller never holds them, and [`Entropy`] is the public face
    /// for the non-secret identifiers a daemon mints. One field for each keeps
    /// the two uses from being read as one.
    entropy: Entropy,
}

impl Vault {
    /// Binds the vault to an already-connected pool and a resolved key.
    #[must_use]
    pub const fn new(database: Db, kek: Arc<Kek>, entropy: Entropy) -> Self {
        Self {
            directory: Directory::new(database),
            activity_streams: None,
            kek,
            sealer: Sealer::new(),
            entropy,
        }
    }

    /// Enables best-effort history notifications for this vault's writes.
    #[must_use]
    pub fn with_activity_notices(mut self, notices: afd_turns::view::activity::Notices) -> Self {
        self.activity_streams = Some(notices);
        self
    }

    /// Commits a vault mutation and announces its receipts after releasing the connection.
    ///
    /// # Errors
    /// Returns the commit refusal without publishing uncommitted history.
    pub async fn commit_activity(
        &self,
        transaction: sqlx::Transaction<'static, sqlx::Postgres>,
        announcement: afd_turns::view::activity::Announcement,
    ) -> Result<(), sqlx::Error> {
        afd_turns::view::activity::commit(transaction, announcement, self.activity_streams.as_ref())
            .await
    }

    /// The key-less half — the list, and the delete.
    ///
    /// Handed out rather than re-exposed as methods here, so a caller that only
    /// reads holds a value that only reads.
    #[must_use]
    pub const fn directory(&self) -> &Directory {
        &self.directory
    }

    /// Whether this vault reads and writes through `pool`, so a caller already
    /// holding a connection from `pool` can fold non-secret metadata reads onto
    /// that connection without checking out a second one.
    #[must_use]
    pub fn uses_pool(&self, pool: &Db) -> bool {
        self.directory.database.same_pool(pool)
    }
}

#[cfg(all(test, feature = "test-util"))]
mod pool_tests;

mod stored_envelope;
pub use self::stored_envelope::StoredEnvelope;
