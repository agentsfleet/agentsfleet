//! A microVM's own snapshots: the chunks of its workspace's volume, published
//! into the chunk store its build was handed, and a saved generation put in
//! the volume's place while the guest holds the disk unmounted.
//!
//! ```text
//!   rewind(ref, source)
//!     the map saved under the ref's identifier, at its generation
//!     staged   whole: every chunk fetched and checked first
//!              lazily: nothing fetched; each chunk read when the guest reads it
//!     guest    detach: every process ended, the disk unmounted
//!     host     its cache of the device written back and dropped ─► the staged
//!              generation adopted ─► the cache dropped again
//!     guest    attach: the disk mounted, the environment built
//! ```
//!
//! A generation that cannot be read whole is never adopted, so the workspace
//! is as it was. A source handed to one restore is read whole, since nothing
//! holds it after; the store the build was handed outlives the sandbox, so a
//! restore from it reads lazily.

use std::sync::{Arc, Mutex, PoisonError};

use af_chunk_store::{BlockMap, ChunkSource, ChunkStore};
use af_core::id::Uuid7;
use afr_engine::error::snapshot_refused;
use afr_engine::{Result, Sandbox as _, SnapshotRef, SnapshotRefusal};
use afr_volume::{Device, Staged};

use super::vm::Vm;

/// Why a rewind with no device to rewind is refused: no boot serves one.
const NO_DEVICE: &str = "the sandbox's volume is served by no device";

/// The store a sandbox's snapshots go to, if its build was handed one, and
/// the generation its next take is a delta on.
#[derive(Debug)]
pub(crate) struct BlockSnapshots {
    store: Option<Arc<dyn ChunkStore>>,
    /// The last generation taken or restored, while the store names it.
    last: Mutex<Option<Uuid7>>,
}

impl BlockSnapshots {
    /// Snapshots published into `store`.
    pub(crate) const fn new(store: Option<Arc<dyn ChunkStore>>) -> Self {
        Self {
            store,
            last: Mutex::new(None),
        }
    }

    /// The store, if the build was handed one.
    pub(super) const fn store(&self) -> Option<&Arc<dyn ChunkStore>> {
        self.store.as_ref()
    }

    /// The store, or the refusal of a sandbox whose build was handed none.
    pub(super) fn held(&self) -> Result<&Arc<dyn ChunkStore>> {
        self.store
            .as_ref()
            .ok_or_else(|| snapshot_refused(SnapshotRefusal::Store))
    }

    /// The generation the next take is a delta on, if any.
    pub(super) fn last(&self) -> Option<Uuid7> {
        self.held_last().clone()
    }

    /// Records `id` as taken or restored: the volume is that generation and
    /// what was written since.
    pub(super) fn taken(&self, id: &Uuid7) {
        *self.held_last() = Some(id.clone());
    }

    /// Records `id` as forgotten: when it was the last, the next take is
    /// whole.
    pub(super) fn forgotten(&self, id: &Uuid7) {
        let mut last = self.held_last();
        if last.as_ref() == Some(id) {
            *last = None;
        }
    }

    fn held_last(&self) -> std::sync::MutexGuard<'_, Option<Uuid7>> {
        // Nothing panics while the lock is held, so a poisoned one still
        // holds a whole value.
        self.last.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Where a rewind reads a saved generation from.
pub(super) enum From<'a> {
    /// A source handed to this restore alone: read whole, now.
    Whole(&'a dyn ChunkSource),
    /// A source that outlives the sandbox: read as the guest reads.
    Lazily(Arc<dyn ChunkSource>),
}

impl Vm {
    /// Puts the generation `snapshot` saved in the volume's place, inside
    /// the running guest: every process of its environment ends, and the
    /// workspace it mounts again is the one saved.
    ///
    /// # Errors
    /// The source names no volume under the snapshot's identifier, or
    /// another generation; a chunk would not read; or the guest would not
    /// let the disk go or take it back. Short of a guest that will not
    /// attach, the workspace is the one saved or the one it was.
    pub(super) async fn rewind(&self, snapshot: &SnapshotRef, from: From<'_>) -> Result<()> {
        let (volume, id) = (&self.kept.volume, snapshot.id().clone());
        let staged = match from {
            From::Whole(source) => {
                let map = saved(source, snapshot).await?;
                volume.stage_whole(id, &map, source).await?
            }
            From::Lazily(source) => {
                let map = saved(&*source, snapshot).await?;
                volume.stage_lazy(id, map, source)?
            }
        };
        let agent = self.agent();
        agent.detach().await?;
        let rewound = self.adopted(staged).await;
        // Attached again whatever the rewind did: the volume is the saved
        // generation, or the one it was.
        agent.attach().await?;
        rewound?;
        self.kept.blocks.taken(snapshot.id());
        Ok(())
    }

    /// Adopts `staged` between two drops of the host's own cache of the
    /// device: the first writes back what the monitor still held for the
    /// old generation, the second keeps a page of it from being read again.
    async fn adopted(&self, staged: Staged) -> Result<()> {
        let device = self.device()?;
        device.forget_cached().await?;
        self.kept.volume.adopt(staged)?;
        Ok(device.forget_cached().await?)
    }

    /// The block device this boot serves the volume as.
    pub(super) fn device(&self) -> Result<&Device> {
        let device = self.parts.device.as_ref();
        device.ok_or_else(|| afr_engine::error::unconfined(NO_DEVICE))
    }
}

/// The map `snapshot` saved into `source`, once it names the generation
/// `source` holds under its identifier.
async fn saved(source: &dyn ChunkSource, snapshot: &SnapshotRef) -> Result<BlockMap> {
    let stored = source.blocks(snapshot.id()).await?;
    if stored.generation != snapshot.generation() {
        return Err(snapshot_refused(SnapshotRefusal::Generation));
    }
    Ok(stored.map)
}
