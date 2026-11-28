//! A fake sandbox whose workspace is a volume: its snapshots hold it as
//! chunks, and record what each quiesce was asked and each release told.
//!
//! ```text
//!   quiesce(parent)  parent is the generation last committed ─► a delta on it
//!                    otherwise ─► the whole volume, no parent
//!   release(id)      id is the generation the next quiesce is a delta on
//! ```

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use af_chunk_store::{Change, ChunkKey, ChunkSource};
use af_core::id::Uuid7;
use afr_engine::{PausedWork, Quiesced, SnapshotFormat, SnapshotRef, Snapshots};
use futures_util::{StreamExt as _, stream::BoxStream};
use zeroize::Zeroizing;

/// What a fake volume says to everything but a quiesce.
const QUIESCE_ONLY: &str = "the fake volume only quiesces";

/// The volume a fake sandbox keeps its workspace as.
#[derive(Debug, Default)]
pub(crate) struct FakeVolume {
    /// The chunks its next quiesce yields, each by its place.
    pub(crate) chunks: Mutex<BTreeMap<u64, Vec<u8>>>,
    /// The generation it was last saved as.
    pub(crate) base: Mutex<Option<Uuid7>>,
    /// The parent each quiesce was asked for.
    pub(crate) asked: Mutex<Vec<Option<Uuid7>>>,
    /// What each release was told its save committed.
    pub(crate) released: Mutex<Vec<Option<Uuid7>>>,
    /// Each chunk size it was told to keep.
    pub(crate) cut: Mutex<Vec<u64>>,
}

/// What `lock` guards; a test that panicked holding it left it whole.
fn held<T>(lock: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    lock.lock().unwrap_or_else(PoisonError::into_inner)
}

fn quiesce_only<T>() -> afr_engine::Result<T> {
    Err(std::io::Error::other(QUIESCE_ONLY).into())
}

#[async_trait::async_trait]
impl Snapshots for FakeVolume {
    fn format(&self) -> SnapshotFormat {
        SnapshotFormat::Blocks
    }

    async fn quiesce(&self, parent: Option<&Uuid7>) -> afr_engine::Result<Box<dyn Quiesced + '_>> {
        held(&self.asked).push(parent.cloned());
        let delta = parent.filter(|parent| held(&self.base).as_ref() == Some(*parent));
        Ok(Box::new(Fixed {
            volume: self,
            parent: delta.cloned(),
            chunks: held(&self.chunks).clone(),
        }))
    }

    async fn publish<'a>(
        &'a self,
        _quiesced: Box<dyn Quiesced + 'a>,
        _id: Uuid7,
    ) -> afr_engine::Result<SnapshotRef> {
        quiesce_only()
    }

    async fn take(&self, _id: Uuid7) -> afr_engine::Result<SnapshotRef> {
        quiesce_only()
    }

    async fn restore(&self, _snapshot: &SnapshotRef) -> afr_engine::Result<()> {
        quiesce_only()
    }

    async fn restore_from(
        &self,
        _snapshot: &SnapshotRef,
        _source: &dyn ChunkSource,
    ) -> afr_engine::Result<()> {
        quiesce_only()
    }

    async fn cut_as(&self, chunk_bytes: u64) -> afr_engine::Result<()> {
        held(&self.cut).push(chunk_bytes);
        Ok(())
    }

    async fn forget(&self, _snapshot: &SnapshotRef) -> afr_engine::Result<()> {
        quiesce_only()
    }
}

/// One quiesce of a fake volume.
struct Fixed<'a> {
    volume: &'a FakeVolume,
    parent: Option<Uuid7>,
    chunks: BTreeMap<u64, Vec<u8>>,
}

#[async_trait::async_trait]
impl Quiesced for Fixed<'_> {
    fn changes(&self) -> BoxStream<'_, afr_engine::Result<Change>> {
        let chunks = self.chunks.iter().map(|(index, bytes)| {
            Ok(Change::Chunk {
                key: ChunkKey::Block {
                    index: *index,
                    chunk_bytes: af_chunk_store::BLOCK_BYTES,
                },
                bytes: Zeroizing::new(bytes.clone()),
            })
        });
        futures_util::stream::iter(chunks).boxed()
    }

    fn parent(&self) -> Option<&Uuid7> {
        self.parent.as_ref()
    }

    fn paused_work(&self) -> PausedWork {
        let bytes = self.chunks.values().map(Vec::len).sum::<usize>();
        PausedWork {
            entries: 0,
            changed_bytes: crate::byte_count(bytes),
        }
    }

    async fn release(self: Box<Self>, committed: Option<&Uuid7>) -> afr_engine::Result<()> {
        held(&self.volume.released).push(committed.cloned());
        if let Some(generation) = committed {
            *held(&self.volume.base) = Some(generation.clone());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use af_core::id::Uuid7;
    use afr_engine::{Environment, Root, SnapshotFormat, SnapshotRef, Snapshots as _};

    use super::FakeVolume;

    /// A fake volume holds its workspace for a save and does nothing else a
    /// sandbox's snapshots do: a test that reaches for more is told.
    #[tokio::test]
    async fn a_fake_volume_only_quiesces() -> Result<(), Box<dyn std::error::Error>> {
        let volume = FakeVolume::default();
        let id = Uuid7::parse(crate::test_util::RUN_ID)?;
        let environment = Environment {
            engine: af_wire::runner::SandboxEngine::Firecracker,
            root: Root::Host,
            guest_agent: None,
        };
        let taken = SnapshotRef::new(id.clone(), environment, 1, SnapshotFormat::Blocks);
        let source = af_chunk_store::MemoryStore::default();

        let quiesced = volume.quiesce(None).await?;
        assert!(volume.publish(quiesced, id.clone()).await.is_err());
        assert!(volume.take(id).await.is_err());
        assert!(volume.restore(&taken).await.is_err());
        assert!(volume.restore_from(&taken, &source).await.is_err());
        assert!(volume.forget(&taken).await.is_err());
        Ok(())
    }
}
