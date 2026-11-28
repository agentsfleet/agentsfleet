//! A sandbox's volume as a save reads it: tenant code held still, the
//! guest's writes flushed to the volume, one switch, and tenant code let run
//! on; the fixed chunks read after.
//!
//! ```text
//!   pause          the guest agent freezes the tenant leaf
//!   quiesce_under  the guest agent flushes the workspace
//!                  ─► the host writes back its cache of the device
//!                  ─► switch(parent)
//!   resume         the leaf thawed
//!   changes        each fixed chunk as it stood, read off the runtime
//!   release        the volume told what was committed
//! ```
//!
//! The pause grows only with what the guest had not yet written back: the
//! switch reads no chunk, and nothing is copied until tenant code runs on.
//!
//! The guest's flush ends with writes its file system issued after its last
//! barrier, and the monitor holds those in the host's cache of the device.
//! The host writes that cache back before the switch, so the volume holds
//! every write the guest's flush made, whatever the guest's file system
//! orders last.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use af_chunk_store::{Change, ChunkKey};
use af_core::id::Uuid7;
use afr_engine::{Paused, PausedWork, Resumed, WorkspaceVolume};
use afr_guest_client::GuestAgent;
use futures_util::{StreamExt as _, stream::BoxStream};

use crate::error::Result;
use crate::volume::{Quiesce, Volume};

/// What stands between a monitor's writes and the volume: the host's own
/// cache of the drive the volume is served as. Every [`crate::Served`]
/// drive is one.
#[async_trait::async_trait]
pub trait HostCache: Send + Sync + std::fmt::Debug {
    /// Writes back every write the host still holds for the drive; returns
    /// once the volume holds them.
    ///
    /// # Errors
    /// The drive could not be opened or would not write back.
    async fn settle(&self) -> Result<()>;
}

/// The workspace `volume` serves to the guest `agent` answers for.
#[derive(Debug)]
pub struct BlockVolume<'a> {
    agent: &'a dyn GuestAgent,
    host: &'a dyn HostCache,
    volume: Arc<Volume>,
    /// Whether the pause froze the tenant leaf, so the resume thaws it.
    frozen: AtomicBool,
}

impl<'a> BlockVolume<'a> {
    /// `volume`, as the guest behind `agent` writes it through the device
    /// whose cache on the host is `host`.
    #[must_use]
    pub const fn new(
        agent: &'a dyn GuestAgent,
        host: &'a dyn HostCache,
        volume: Arc<Volume>,
    ) -> Self {
        Self {
            agent,
            host,
            volume,
            frozen: AtomicBool::new(false),
        }
    }
}

#[async_trait::async_trait]
impl WorkspaceVolume for BlockVolume<'_> {
    type Quiesce = Quiesce;

    /// Freezes the tenant leaf; a freeze that failed is thawed again.
    async fn pause(&self) -> afr_engine::Result<()> {
        match self.agent.freeze_tenant().await {
            Ok(()) => {
                self.frozen.store(true, Ordering::SeqCst);
                Ok(())
            }
            Err(failure) => {
                afr_engine::thaw_failed_freeze(self.agent).await;
                Err(failure.into())
            }
        }
    }

    /// Has the guest write the workspace back, then the host what it holds
    /// of those writes, then switches the volume: no later write changes
    /// what the quiesce reads.
    async fn quiesce_under(
        &self,
        _paused: &Paused,
        parent: Option<&Uuid7>,
    ) -> afr_engine::Result<Quiesce> {
        self.agent.flush().await?;
        self.host.settle().await?;
        Ok(self.volume.switch(parent)?)
    }

    /// Thaws the leaf the pause froze, if it froze one.
    async fn resume(&self) -> afr_engine::Result<()> {
        if self.frozen.swap(false, Ordering::SeqCst) {
            self.agent.thaw_tenant().await?;
        }
        Ok(())
    }

    /// Each chunk the quiesce fixed, as it stood then, in volume order; a
    /// whole save leaves out a chunk of zeros.
    fn changes<'a>(
        &'a self,
        quiesce: &'a Resumed<Quiesce>,
    ) -> BoxStream<'a, afr_engine::Result<Change>> {
        let quiesce = quiesce.quiesce();
        let (ticket, chunk_bytes) = (quiesce.ticket(), quiesce.chunk_bytes());
        futures_util::stream::iter(quiesce.chunks())
            .filter_map(move |index| {
                let (index, volume) = (*index, Arc::clone(&self.volume));
                async move {
                    // Off the runtime: a chunk still at its generation is
                    // fetched by a thread that may wait on it.
                    let read = tokio::task::spawn_blocking(move || volume.chunk(ticket, index));
                    match read.await {
                        Ok(Ok(Some(bytes))) => Some(Ok(Change::Chunk {
                            key: ChunkKey::Block { index, chunk_bytes },
                            bytes,
                        })),
                        Ok(Ok(None)) => None,
                        Ok(Err(unread)) => Some(Err(unread.into())),
                        Err(ended) => Some(Err(ended.into())),
                    }
                }
            })
            .boxed()
    }

    /// The pause read no entry and copied no byte; what it fixed is its
    /// chunks.
    fn paused_work(&self, quiesce: &Resumed<Quiesce>) -> PausedWork {
        PausedWork {
            entries: 0,
            changed_bytes: quiesce.quiesce().bytes(),
        }
    }

    fn parent<'a>(&self, quiesce: &'a Resumed<Quiesce>) -> Option<&'a Uuid7> {
        quiesce.quiesce().parent()
    }

    async fn release(
        &self,
        quiesce: Resumed<Quiesce>,
        committed: Option<&Uuid7>,
    ) -> afr_engine::Result<()> {
        Ok(self.volume.release(&quiesce.into_quiesce(), committed)?)
    }
}
