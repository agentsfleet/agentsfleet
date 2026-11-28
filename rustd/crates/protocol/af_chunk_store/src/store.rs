//! Where a save's changes are published, and where a restore reads them back.
//!
//! ```text
//!   publish(id, parent) ─► add(change) … ─► commit ─► generation
//!   tree(id) ─► Stored { generation, tree }     read(object) ─► plaintext
//!   blocks(id) ─► StoredBlocks { generation, map }   a volume saved as blocks
//!   read_window(objects) ─► each object's plaintext, read together
//! ```
//!
//! The supervisor's store publishes over signed links and reads through
//! [`crate::open`]'s check; the in-memory one behind `test-util` holds
//! everything in the process. Neither hands a key or a link to anything it
//! reads for or writes from: it lives on the host, never in a guest.

use std::fmt;

use af_core::id::Uuid7;
use futures_util::future::try_join_all;
use zeroize::Zeroizing;

use crate::error::refused;
use crate::{Change, Resolved, Result, StoredBlocks};

/// How many objects one restore read names, so how many are in flight and
/// held in memory together.
///
/// Four is the runner's own bound of transfers to one file operation, the
/// count a save's upload batch PUTs at once: a restore holds at most four
/// chunks of [`af_wire::durable_task::CHECKPOINT_OBJECT_BYTES`], 32 MiB of
/// plaintext, for each file operation the runner admits
/// (`docs/architecture/checkpoints.md`, Sizes and transfer limits).
pub const READ_WINDOW: usize = 4;

/// Why a source that holds only trees names no volume.
const NO_BLOCKS: &str = "the source holds no generation saved as blocks";

/// One saved tree, as the store that holds it names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    /// The generation its publication committed as.
    pub generation: u64,
    /// The tree it resolves to, its chain applied.
    pub tree: Resolved,
}

/// What a restore reads a saved tree back from.
#[async_trait::async_trait]
pub trait ChunkSource: Send + Sync + fmt::Debug {
    /// The tree saved under `id`.
    ///
    /// # Errors
    /// The store names nothing under `id`, or could not be read.
    async fn tree(&self, id: &Uuid7) -> Result<Stored>;

    /// The volume saved under `id`, as the map of its chunks. A source that
    /// holds only trees refuses.
    ///
    /// # Errors
    /// The store names no volume under `id`, or could not be read.
    async fn blocks(&self, _id: &Uuid7) -> Result<StoredBlocks> {
        Err(refused(NO_BLOCKS))
    }

    /// The plaintext of `object`, once it passed its check.
    ///
    /// # Errors
    /// The object is not stored, or failed its check.
    async fn read(&self, object: &str) -> Result<Zeroizing<Vec<u8>>>;

    /// The plaintext of each of `objects`, in their order, read together: a
    /// caller names at most [`READ_WINDOW`], so that many reads are in
    /// flight at once and no more. A source that authorizes its reads
    /// answers a window under one authorization.
    ///
    /// # Errors
    /// The first read to fail; the others are dropped unread.
    async fn read_window(&self, objects: &[String]) -> Result<Vec<Zeroizing<Vec<u8>>>> {
        try_join_all(objects.iter().map(|object| self.read(object))).await
    }
}

/// A [`ChunkSource`] a save publishes into.
#[async_trait::async_trait]
pub trait ChunkStore: ChunkSource {
    /// Opens the publication of a tree to be named `id`: the changes since
    /// `parent`, or the whole tree when it names none. Nothing is named `id`
    /// until [`Publication::commit`] answers.
    ///
    /// # Errors
    /// `parent` names nothing this store holds, or `id` is taken.
    async fn publish(
        &self,
        id: &Uuid7,
        parent: Option<&Uuid7>,
    ) -> Result<Box<dyn Publication + '_>>;

    /// Stops naming `id`, so what nothing else names may be collected.
    ///
    /// # Errors
    /// The store names nothing under `id`.
    async fn forget(&self, id: &Uuid7) -> Result<()>;
}

/// One publication under way; dropped uncommitted, it names nothing.
#[async_trait::async_trait]
pub trait Publication: Send {
    /// Takes the next change: an entry, or a chunk of the file entry before it.
    ///
    /// # Errors
    /// A chunk with no file entry before it, out of order, or not stored.
    async fn add(&mut self, change: Change) -> Result<()>;

    /// Names the tree, and answers the generation it committed as.
    ///
    /// # Errors
    /// The commit was refused; nothing is named.
    async fn commit(self: Box<Self>) -> Result<u64>;
}

#[cfg(test)]
#[path = "store_tests.rs"]
mod tests;
