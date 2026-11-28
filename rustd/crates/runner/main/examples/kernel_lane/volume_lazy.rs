//! A restored guest runs before its last chunk arrives. A generation is
//! saved from one microVM's volume, the default 4 GiB, and restored in
//! place from the store its build was handed; the guest then reads 10 MiB of
//! a 256 MiB file. The store is asked only for the chunks the guest's reads
//! reach, each once, and for fewer than the generation holds.
//!
//! This is the engine's half of a lazy restore. A run's own restore, from a
//! daemon checkpoint through the supervisor, still lands a generation saved
//! as files; the trial that times its first model request waits on that
//! path publishing blocks.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex, PoisonError};

use af_chunk_store::{
    BlockMap, ChunkSource, ChunkStore, MemoryStore, Publication, Result as StoreResult, Stored,
    StoredBlocks,
};
use af_core::id::Uuid7;
use afr_engine::{Engine as _, Sandbox, fresh_sandbox_id};
use libtest_mimic::Failed;
use zeroize::Zeroizing;

use crate::lane::{Lane, id_of, isolated};
use crate::run::{expect, run, runtime, shell, within};
use crate::trials::Body;

/// Writes a 256 MiB file of random bytes and prints the digest of its
/// first 10 MiB.
const WRITE_FILE: &str = "dd if=/dev/urandom of=/workspace/large bs=1M count=256 2>/dev/null \
     && sync && head -c 10485760 /workspace/large | sha256sum";
/// Prints the digest of the file's first 10 MiB, read from the drive.
const READ_TEN: &str = "dd if=/workspace/large iflag=direct bs=1M count=10 2>/dev/null | sha256sum";
/// The file's length, and the chunks it alone fills: the least the
/// generation holds, and many more than its first 10 MiB reach.
const FILE_BYTES: u64 = 256 * 1024 * 1024;
const FILE_CHUNKS: u64 = FILE_BYTES / af_chunk_store::BLOCK_BYTES;

/// The trial, by the name the lane reports it under.
pub(crate) const TRIALS: &[(&str, Body)] = &[(
    "test_a_restored_guest_reads_before_every_chunk_is_fetched",
    reads_before_every_chunk,
)];

fn reads_before_every_chunk(lane: &Lane) -> Result<(), Failed> {
    let id = id_of("volume-lazy");
    runtime().block_on(async {
        let engine = lane.microvms()?;
        let counting = Arc::new(Counting::default());
        let store: Arc<dyn ChunkStore> = Arc::<Counting>::clone(&counting);
        let sandbox = engine
            .prepare(isolated(&engine, &id)?.with_store(&store))
            .await?;
        within(sandbox, async |sandbox| restored(sandbox, &counting).await).await
    })
}

/// Saves a generation holding the file, deletes the file, restores the
/// generation in place and reads the file's head: it reads back as saved,
/// from fewer chunks than the generation holds. A forgotten generation is
/// fetched whole first.
async fn restored(sandbox: &dyn Sandbox, counting: &Counting) -> Result<(), Failed> {
    let agent = sandbox.agent();
    let snapshots = sandbox.snapshots().ok_or("the sandbox offers snapshots")?;
    let written = run(agent, shell(WRITE_FILE)).await?.output;
    let snapshot = snapshots.take(fresh_sandbox_id()).await?;
    let saved = counting.inner.blocks(snapshot.id()).await?.map;
    run(agent, shell("rm /workspace/large; sync")).await?;

    snapshots.restore(&snapshot).await?;
    let read = run(agent, shell(READ_TEN)).await?.output;

    expect(
        !written.trim().is_empty() && read == written,
        format!("the first 10 MiB read back as saved, got {read:?} for {written:?}"),
    )?;
    fetched_as_read(&saved, counting)?;
    snapshots.forget(&snapshot).await?;
    expect(
        counting.fetched().len() == saved.chunks().count(),
        "a forgotten generation was fetched whole first",
    )
}

/// The store was asked for some of `saved`'s chunks and not all, each once,
/// and for no object the generation does not name.
fn fetched_as_read(saved: &BlockMap, counting: &Counting) -> Result<(), Failed> {
    let (total, fetched) = (saved.chunks().count(), counting.fetched());
    expect(
        u64::try_from(total).is_ok_and(|total| total >= FILE_CHUNKS),
        format!("the generation holds the file's chunks, got {total}"),
    )?;
    expect(
        !fetched.is_empty() && fetched.len() < total,
        format!(
            "the guest read with {} of {total} chunks fetched",
            fetched.len()
        ),
    )?;
    expect(
        counting.reads() == fetched.len(),
        format!(
            "each chunk the device served was fetched once: {} reads of {} objects",
            counting.reads(),
            fetched.len()
        ),
    )?;
    let named: BTreeSet<&str> = saved.chunks().map(|(_, object)| object).collect();
    expect(
        fetched.iter().all(|object| named.contains(object.as_str())),
        "every object fetched is one the generation names",
    )
}

/// A store in memory that records each object it is read for.
#[derive(Debug, Default)]
struct Counting {
    inner: MemoryStore,
    read: Mutex<Vec<String>>,
}

impl Counting {
    /// How many reads it answered.
    fn reads(&self) -> usize {
        self.read
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .len()
    }

    /// The distinct objects it was read for.
    fn fetched(&self) -> BTreeSet<String> {
        let read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        read.iter().cloned().collect()
    }
}

#[async_trait::async_trait]
impl ChunkSource for Counting {
    async fn tree(&self, id: &Uuid7) -> StoreResult<Stored> {
        self.inner.tree(id).await
    }

    async fn blocks(&self, id: &Uuid7) -> StoreResult<StoredBlocks> {
        self.inner.blocks(id).await
    }

    async fn read(&self, object: &str) -> StoreResult<Zeroizing<Vec<u8>>> {
        self.read
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(object.to_owned());
        self.inner.read(object).await
    }
}

#[async_trait::async_trait]
impl ChunkStore for Counting {
    async fn publish(
        &self,
        id: &Uuid7,
        parent: Option<&Uuid7>,
    ) -> StoreResult<Box<dyn Publication + '_>> {
        self.inner.publish(id, parent).await
    }

    async fn forget(&self, id: &Uuid7) -> StoreResult<()> {
        self.inner.forget(id).await
    }
}
