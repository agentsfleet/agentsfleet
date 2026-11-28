//! A microVM's snapshots: the chunks of its workspace's volume, fixed at one
//! switch under the quiesce pause, published into the chunk store its build
//! was handed, and restored inside the running VM.
//!
//! ```text
//!   quiesce(parent)  freeze tenant ─► guest flush ─► host write-back ─► switch ─► thaw
//!   publish(q, id)   the fixed chunks ─► store ─► release(q, id)
//!   take(id)         quiesce(the last taken or restored) ─► publish
//!   restore(ref)     blocks: rewound lazily from the build's store
//!                    files:  renewed and imported, as a generation saved as files lands
//!   restore_from(ref, source)   the same from a source handed over, read whole
//!   restore_lazily(ref, source) the same from a source it keeps, read as the guest reads
//!   cut_as(bytes)    the volume filled, then cut into chunks of another size
//!   every restore    ─► the run's hosts file again ─► its plan read back
//! ```
//!
//! The monitor keeps running through all of it: a restore ends every process
//! of the guest's inner environment and builds it again, and returns only
//! once the run's egress plan reads back in force, so a snapshot taken under
//! an older plan never brings it back. A ref is held to the sandbox's
//! environment before anything is read, whichever way it was saved.

use std::sync::Arc;

use af_chunk_store::ChunkSource;
use af_core::id::Uuid7;
use afr_engine::{
    Quiesced, Result, SnapshotFormat, SnapshotRef, Snapshots, publish_quiesced, quiesce,
    until_in_force,
};
use afr_volume::BlockVolume;

use super::super::blocks::From;
use super::{Reach, Vm, resolve};

/// Why a size no volume is cut into is refused.
const MISCUT: &str = "a volume's chunk is a power of two from one sector to one object";

#[async_trait::async_trait]
impl Snapshots for Vm {
    fn format(&self) -> SnapshotFormat {
        SnapshotFormat::Blocks
    }

    async fn quiesce(&self, parent: Option<&Uuid7>) -> Result<Box<dyn Quiesced + '_>> {
        let volume = Arc::clone(&self.kept.volume);
        let volume = BlockVolume::new(&self.client, self.device()?, volume);
        Ok(Box::new(quiesce(volume, parent).await?))
    }

    async fn publish<'a>(
        &'a self,
        quiesced: Box<dyn Quiesced + 'a>,
        id: Uuid7,
    ) -> Result<SnapshotRef> {
        let blocks = &self.kept.blocks;
        let generation = publish_quiesced(blocks.store(), quiesced, &id).await?;
        blocks.taken(&id);
        let environment = self.kept.environment.clone();
        Ok(SnapshotRef::new(
            id,
            environment,
            generation,
            SnapshotFormat::Blocks,
        ))
    }

    async fn take(&self, id: Uuid7) -> Result<SnapshotRef> {
        let parent = self.kept.blocks.last();
        let quiesced = Snapshots::quiesce(self, parent.as_ref()).await?;
        self.publish(quiesced, id).await
    }

    /// Restores the workspace from the store the build was handed, as
    /// [`Snapshots::restore_from`] does, its chunks read as the guest reads
    /// them.
    async fn restore(&self, snapshot: &SnapshotRef) -> Result<()> {
        snapshot.restores_on(&self.kept.environment)?;
        match snapshot.format() {
            SnapshotFormat::Files => self.kept.files.restore(self, snapshot).await?,
            SnapshotFormat::Blocks => {
                let store = Arc::clone(self.kept.blocks.held()?);
                self.rewind(snapshot, From::Lazily(store)).await?;
            }
        }
        self.in_force_again().await
    }

    /// Restores the workspace inside the running VM, then gives the renewed
    /// environment the run's hosts file again and reads the run's plan back
    /// in force before the guest agent serves anything.
    async fn restore_from(&self, snapshot: &SnapshotRef, source: &dyn ChunkSource) -> Result<()> {
        snapshot.restores_on(&self.kept.environment)?;
        match snapshot.format() {
            SnapshotFormat::Files => {
                let files = &self.kept.files;
                files.restore_from(self, snapshot, source).await?;
            }
            SnapshotFormat::Blocks => self.rewind(snapshot, From::Whole(source)).await?,
        }
        self.in_force_again().await
    }

    /// Restores as [`Snapshots::restore_from`] does, a generation saved as
    /// blocks read as the guest reads it: `source` stays the volume's
    /// origin until the volume holds every chunk.
    async fn restore_lazily(
        &self,
        snapshot: &SnapshotRef,
        source: Arc<dyn ChunkSource>,
    ) -> Result<()> {
        snapshot.restores_on(&self.kept.environment)?;
        match snapshot.format() {
            SnapshotFormat::Files => {
                let files = &self.kept.files;
                files.restore_from(self, snapshot, source.as_ref()).await?;
            }
            SnapshotFormat::Blocks => self.rewind(snapshot, From::Lazily(source)).await?,
        }
        self.in_force_again().await
    }

    /// Cuts the volume anew once it holds every chunk of the generation it
    /// may still read, whose chunks are named at the size it has.
    async fn cut_as(&self, chunk_bytes: u64) -> Result<()> {
        let chunk = af_chunk_store::ChunkBytes::new(chunk_bytes);
        let chunk = chunk.ok_or_else(|| afr_engine::error::unconfined(MISCUT))?;
        self.kept.volume.fill().await?;
        Ok(self.kept.volume.cut(chunk)?)
    }

    /// Stops the store naming `snapshot`. The volume may still read chunks
    /// of a generation saved as blocks, so it fetches what it lacks first.
    async fn forget(&self, snapshot: &SnapshotRef) -> Result<()> {
        if snapshot.format() == SnapshotFormat::Files {
            return self.kept.files.forget(snapshot).await;
        }
        let store = self.kept.blocks.held()?;
        self.kept.volume.fill().await?;
        store.forget(snapshot.id()).await?;
        self.kept.blocks.forgotten(snapshot.id());
        Ok(())
    }
}

impl Vm {
    /// Gives the renewed environment the run's hosts file again and reads
    /// the run's plan back in force: what a restore returns after.
    async fn in_force_again(&self) -> Result<()> {
        let plan = &self.kept.plan;
        if let Reach::Allowed(allowlist) = &plan.reach {
            resolve(&self.client, allowlist).await?;
        }
        let within = self.shared.config.tuning.ready_timeout;
        until_in_force(self, plan.generation, within).await
    }
}
