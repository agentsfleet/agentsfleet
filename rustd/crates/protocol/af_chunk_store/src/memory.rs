//! A chunk store held in the process, for a test or a lane that has no bucket
//! (`test-util`). It counts every chunk read, so a caller can prove a refusal
//! came before any.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_wire::durable_task::{CheckpointEntry, CheckpointFile};
use zeroize::Zeroizing;

use crate::error::{Result, refused};
use crate::store::{ChunkSource, ChunkStore, Publication, Stored};
use crate::{BlockMap, Change, ChunkBytes, ChunkKey, Resolved, StoredBlocks};

/// Why a name or an object is not found.
const NOT_NAMED: &str = "the store names no tree under that identifier";
const NOT_STORED: &str = "the store holds no such object";
/// Why a publication's name is refused.
const TAKEN: &str = "the store already names a tree under that identifier";
/// Why a chunk is refused.
const ORPHAN_CHUNK: &str = "a chunk does not follow its file's entry in order";
/// Why a name is read, or a change published, as the other kind of save.
const NOT_A_TREE: &str = "the store names a volume, not a tree, under that identifier";
const NOT_A_VOLUME: &str = "the store names a tree, not a volume, under that identifier";
const MIXED: &str = "a publication holds a tree or a volume, never both";
const MISCUT: &str = "a volume's chunks are all of the one size it was cut into";

/// Every tree it names and every object they hold, in memory.
#[derive(Debug, Default)]
pub struct MemoryStore {
    held: Mutex<Held>,
    reads: AtomicU64,
}

#[derive(Debug, Default)]
struct Held {
    named: HashMap<Uuid7, (u64, Saved)>,
    objects: HashMap<String, Zeroizing<Vec<u8>>>,
    generations: u64,
}

/// What one name holds: a tree of files, or a volume's chunks.
#[derive(Debug, Clone)]
enum Saved {
    Files(Resolved),
    Blocks(BlockMap),
}

impl MemoryStore {
    /// How many objects it has read back.
    #[must_use]
    pub fn reads(&self) -> u64 {
        self.reads.load(Ordering::SeqCst)
    }

    fn held(&self) -> MutexGuard<'_, Held> {
        // Nothing panics while the lock is held, so a poisoned one still holds
        // a whole value.
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[async_trait::async_trait]
impl ChunkSource for MemoryStore {
    async fn tree(&self, id: &Uuid7) -> Result<Stored> {
        match self.held().named.get(id) {
            Some((generation, Saved::Files(tree))) => Ok(Stored {
                generation: *generation,
                tree: tree.clone(),
            }),
            Some((_, Saved::Blocks(_))) => Err(refused(NOT_A_TREE)),
            None => Err(refused(NOT_NAMED)),
        }
    }

    async fn blocks(&self, id: &Uuid7) -> Result<StoredBlocks> {
        match self.held().named.get(id) {
            Some((generation, Saved::Blocks(map))) => Ok(StoredBlocks {
                generation: *generation,
                map: map.clone(),
            }),
            Some((_, Saved::Files(_))) => Err(refused(NOT_A_VOLUME)),
            None => Err(refused(NOT_NAMED)),
        }
    }

    async fn read(&self, object: &str) -> Result<Zeroizing<Vec<u8>>> {
        self.reads.fetch_add(1, Ordering::SeqCst);
        self.held()
            .objects
            .get(object)
            .cloned()
            .ok_or_else(|| refused(NOT_STORED))
    }
}

#[async_trait::async_trait]
impl ChunkStore for MemoryStore {
    async fn publish(
        &self,
        id: &Uuid7,
        parent: Option<&Uuid7>,
    ) -> Result<Box<dyn Publication + '_>> {
        let held = self.held();
        if held.named.contains_key(id) {
            return Err(refused(TAKEN));
        }
        let saved = parent
            .map(|parent| {
                let named = held.named.get(parent).ok_or_else(|| refused(NOT_NAMED))?;
                Ok::<_, crate::Error>(named.1.clone())
            })
            .transpose()?;
        Ok(Box::new(Publishing {
            store: self,
            id: id.clone(),
            saved,
            file: None,
            objects: Vec::new(),
        }))
    }

    async fn forget(&self, id: &Uuid7) -> Result<()> {
        self.held()
            .named
            .remove(id)
            .map(drop)
            .ok_or_else(|| refused(NOT_NAMED))
    }
}

/// A publication into a [`MemoryStore`]: what its parent left, or nothing
/// until its first change says which kind of save it is; the file whose
/// chunks are arriving; and the objects to store at the commit.
struct Publishing<'a> {
    store: &'a MemoryStore,
    id: Uuid7,
    saved: Option<Saved>,
    file: Option<CheckpointFile>,
    objects: Vec<(String, Zeroizing<Vec<u8>>)>,
}

impl Publishing<'_> {
    /// The tree being published: its parent's, or an empty one.
    fn tree(&mut self) -> Result<&mut Resolved> {
        match self
            .saved
            .get_or_insert_with(|| Saved::Files(Resolved::default()))
        {
            Saved::Files(tree) => Ok(tree),
            Saved::Blocks(_) => Err(refused(MIXED)),
        }
    }

    /// The volume being published, cut into chunks of `chunk_bytes`: its
    /// parent's, or an empty one. A chunk of another size than the volume
    /// was cut into is refused.
    fn map(&mut self, chunk_bytes: u64) -> Result<&mut BlockMap> {
        let cut = ChunkBytes::new(chunk_bytes).ok_or_else(|| refused(MISCUT))?;
        match self
            .saved
            .get_or_insert_with(|| Saved::Blocks(BlockMap::cut(cut)))
        {
            Saved::Blocks(map) if map.chunk_bytes() == cut => Ok(map),
            Saved::Blocks(_) => Err(refused(MISCUT)),
            Saved::Files(_) => Err(refused(MIXED)),
        }
    }

    /// Applies the file whose chunks have all arrived.
    fn settle(&mut self) -> Result<()> {
        match self.file.take() {
            Some(file) => self.tree()?.apply(CheckpointEntry::File(file)),
            None => Ok(()),
        }
    }

    /// Holds `bytes` for the commit; the object they are stored as.
    fn object(&mut self, bytes: Zeroizing<Vec<u8>>) -> Result<String> {
        let object = Entropy::new().uuid7(af_core::clock::now())?.to_string();
        self.objects.push((object.clone(), bytes));
        Ok(object)
    }
}

#[async_trait::async_trait]
impl Publication for Publishing<'_> {
    async fn add(&mut self, change: Change) -> Result<()> {
        match change {
            Change::Entry(CheckpointEntry::File(mut file)) => {
                self.settle()?;
                self.tree()?;
                file.objects.clear();
                self.file = Some(file);
                Ok(())
            }
            Change::Entry(entry) => {
                self.settle()?;
                self.tree()?.apply(entry)
            }
            Change::Chunk {
                key: ChunkKey::File { path, index },
                bytes,
            } => {
                let next = self.file.as_ref().filter(|file| file.path == path);
                let next = next.map(|file| u64::try_from(file.objects.len()));
                if next != Some(Ok(index)) {
                    return Err(refused(ORPHAN_CHUNK));
                }
                let object = self.object(bytes)?;
                self.file
                    .iter_mut()
                    .for_each(|file| file.objects.push(object.clone()));
                Ok(())
            }
            Change::Chunk {
                key: ChunkKey::Block { index, chunk_bytes },
                bytes,
            } => {
                self.map(chunk_bytes)?;
                let object = self.object(bytes)?;
                self.map(chunk_bytes)?.set(index, object);
                Ok(())
            }
        }
    }

    async fn commit(mut self: Box<Self>) -> Result<u64> {
        self.settle()?;
        let mut held = self.store.held();
        held.generations += 1;
        let generation = held.generations;
        held.objects.extend(self.objects.drain(..));
        let saved = self.saved.take();
        let saved = saved.unwrap_or_else(|| Saved::Files(Resolved::default()));
        held.named.insert(self.id.clone(), (generation, saved));
        Ok(generation)
    }
}

#[cfg(test)]
#[path = "memory_tests.rs"]
mod tests;
