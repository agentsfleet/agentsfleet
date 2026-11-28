//! A volume whose origin fails or stalls after the guest booted on it.
//!
//! ```text
//!   outage   a restored guest reads a chunk its origin can no longer serve
//!            ─► the read fails in the guest, the sandbox reads ended, and no
//!               later save publishes anything
//!   stall    the origin holds a read and never answers it
//!            ─► a kill settles and a destroy returns, the drive is gone and
//!               no task of the monitor or the runner is left in
//!               uninterruptible sleep
//!            ─► the same when the monitor is ended from outside and its
//!               sandbox is let go with no kill (`volume_exiting`)
//! ```
//!
//! A stall is held only until its trial ends: whatever the trial found, the
//! origin fails the read it held before the trial returns, so a trial that
//! fails leaves no request unanswered behind it.
//!
//! Both are the engine's half: the supervisor ends a run whose sandbox
//! reads ended as `sandbox_unavailable`. The bound a kill is held to is the
//! kernel's own, `kernel.hung_task_timeout_secs`, past which it reports a
//! task stuck in that sleep.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::time::Duration;

use af_chunk_store::{
    ChunkSource, ChunkStore, MemoryStore, Publication, Result as StoreResult, Stored, StoredBlocks,
};
use af_core::id::Uuid7;
use afr_engine::{Engine as _, Killed, Sandbox, SandboxState, fresh_sandbox_id};
use libtest_mimic::Failed;
use zeroize::Zeroizing;

use crate::lane::{Lane, id_of, isolated};
use crate::run::{expect, run, runtime, shell, within};
use crate::trials::Body;
use crate::volume_exiting::{hung_task_timeout, uninterruptible, unstuck};

/// Writes a 64 MiB file of random bytes and prints its digest.
const WRITE_FILE: &str = "dd if=/dev/urandom of=/workspace/large bs=1M count=64 2>/dev/null \
     && sync && sha256sum < /workspace/large";
/// Reads the whole file from the drive and says how the read ended.
pub(crate) const READ_FILE: &str = "dd if=/workspace/large iflag=direct bs=1M 2>/dev/null | sha256sum; \
     dd if=/workspace/large of=/dev/null iflag=direct bs=1M 2>/dev/null; echo \"read=$?\"";
/// What a read the drive failed prints.
const READ_FAILED: &str = "read=1";
/// How long a guest's read is given to reach its origin before the origin
/// is checked for it, and how often.
const REACHES_WITHIN: Duration = Duration::from_secs(60);
pub(crate) const POLL: Duration = Duration::from_millis(50);

/// The trials, by the names the lane reports them under.
pub(crate) const TRIALS: &[(&str, Body)] = &[
    (
        "test_an_object_store_outage_during_the_fill_ends_the_run_closed",
        outage_ends_closed,
    ),
    (
        "test_a_dead_block_server_leaves_no_process_in_uninterruptible_sleep",
        stall_leaves_none_stuck,
    ),
];

/// How a faulty store answers a read.
const SERVES: u8 = 0;
const FAILS: u8 = 1;
const STALLS: u8 = 2;

/// A store in memory whose reads can be made to fail, or to go unanswered
/// until it is told to let them go.
#[derive(Debug)]
pub(crate) struct Faulty {
    inner: MemoryStore,
    mode: AtomicU8,
    /// Reads it holds unanswered.
    held: AtomicUsize,
    /// Publications it opened.
    published: AtomicUsize,
    /// Whether the reads it held were let go.
    let_go: tokio::sync::watch::Sender<bool>,
}

impl Default for Faulty {
    fn default() -> Self {
        Self {
            inner: MemoryStore::default(),
            mode: AtomicU8::new(SERVES),
            held: AtomicUsize::new(0),
            published: AtomicUsize::new(0),
            let_go: tokio::sync::watch::Sender::new(false),
        }
    }
}

impl Faulty {
    /// Holds every read from now on, unanswered.
    pub(crate) fn stall(&self) {
        self.mode.store(STALLS, Ordering::Release);
    }

    /// Fails every read it holds and every later one.
    pub(crate) fn let_go(&self) {
        self.mode.store(FAILS, Ordering::Release);
        self.let_go.send_replace(true);
    }

    /// Returns once the guest's read reached it and is held.
    pub(crate) async fn holds_a_read(&self) -> Result<(), Failed> {
        let held = async {
            while self.held.load(Ordering::Acquire) == 0 {
                tokio::time::sleep(POLL).await;
            }
        };
        let reached = tokio::time::timeout(REACHES_WITHIN, held).await;
        expect(
            reached.is_ok(),
            "the guest's read reaches the stalled origin",
        )
    }
}

/// What a read the store fails is refused as.
fn unavailable() -> af_chunk_store::Error {
    af_chunk_store::unavailable(af_core::error_code::RUN_CHECKPOINT_UNAVAILABLE)
}

#[async_trait::async_trait]
impl ChunkSource for Faulty {
    async fn tree(&self, id: &Uuid7) -> StoreResult<Stored> {
        self.inner.tree(id).await
    }

    async fn blocks(&self, id: &Uuid7) -> StoreResult<StoredBlocks> {
        self.inner.blocks(id).await
    }

    async fn read(&self, object: &str) -> StoreResult<Zeroizing<Vec<u8>>> {
        match self.mode.load(Ordering::Acquire) {
            SERVES => self.inner.read(object).await,
            FAILS => Err(unavailable()),
            _stalls => {
                self.held.fetch_add(1, Ordering::AcqRel);
                let mut let_go = self.let_go.subscribe();
                let _told = let_go.wait_for(|let_go| *let_go).await;
                Err(unavailable())
            }
        }
    }
}

#[async_trait::async_trait]
impl ChunkStore for Faulty {
    async fn publish(
        &self,
        id: &Uuid7,
        parent: Option<&Uuid7>,
    ) -> StoreResult<Box<dyn Publication + '_>> {
        self.published.fetch_add(1, Ordering::AcqRel);
        self.inner.publish(id, parent).await
    }

    async fn forget(&self, id: &Uuid7) -> StoreResult<()> {
        self.inner.forget(id).await
    }
}

/// A microVM whose build was handed `faulty`, holding a file saved into it
/// and restored from it lazily, so the file's chunks are still the store's:
/// the file's digest.
pub(crate) async fn restored(sandbox: &dyn Sandbox) -> Result<String, Failed> {
    let agent = sandbox.agent();
    let snapshots = sandbox.snapshots().ok_or("the sandbox offers snapshots")?;
    let written = run(agent, shell(WRITE_FILE)).await?.output;
    let snapshot = snapshots.take(fresh_sandbox_id()).await?;
    run(agent, shell("rm /workspace/large; sync")).await?;
    snapshots.restore(&snapshot).await?;
    expect(!written.trim().is_empty(), "the file was written")?;
    Ok(written)
}

fn outage_ends_closed(lane: &Lane) -> Result<(), Failed> {
    let id = id_of("volume-outage");
    runtime().block_on(async {
        let engine = lane.microvms()?;
        let faulty = Arc::new(Faulty::default());
        let store: Arc<dyn ChunkStore> = Arc::<Faulty>::clone(&faulty);
        let sandbox = engine
            .prepare(isolated(&engine, &id)?.with_store(&store))
            .await?;
        within(sandbox, async |sandbox| {
            let written = restored(sandbox).await?;
            faulty.mode.store(FAILS, Ordering::Release);
            let read = run(sandbox.agent(), shell(READ_FILE)).await?.output;
            expect(
                read.contains(READ_FAILED) && !read.contains(written.trim()),
                format!("the guest's read fails, never short and silent, got {read:?}"),
            )?;
            expect(
                sandbox.state() == SandboxState::Ended,
                "a sandbox whose volume could not read a chunk reads ended",
            )?;
            let before = faulty.published.load(Ordering::Acquire);
            let snapshots = sandbox.snapshots().ok_or("the sandbox offers snapshots")?;
            let taken = snapshots.take(fresh_sandbox_id()).await;
            expect(
                taken.is_err() && faulty.published.load(Ordering::Acquire) == before,
                "no later save publishes a workspace written over a failed read",
            )
        })
        .await
    })
}

fn stall_leaves_none_stuck(lane: &Lane) -> Result<(), Failed> {
    let id = id_of("volume-stalled");
    runtime().block_on(async {
        let engine = lane.microvms()?;
        let faulty = Arc::new(Faulty::default());
        let store: Arc<dyn ChunkStore> = Arc::<Faulty>::clone(&faulty);
        let sandbox = engine
            .prepare(isolated(&engine, &id)?.with_store(&store))
            .await?;
        let bound = hung_task_timeout()?;
        let settled = stalled_then_killed(&*sandbox, &faulty).await;
        let destroyed = tokio::time::timeout(bound, sandbox.destroy()).await;
        faulty.let_go();
        settled?;
        expect(
            matches!(destroyed, Ok(Ok(()))),
            "the sandbox is destroyed within the kernel's bound",
        )?;
        let layer = afr_volume::layer(afr_volume::Layer::default());
        expect(
            layer.delete_leftovers(id.as_str()) == 0,
            "the stalled sandbox's drive is removed with it",
        )?;
        let cleared = tokio::time::timeout(bound, unstuck()).await;
        expect(
            cleared.is_ok(),
            format!(
                "no task is left in uninterruptible sleep, found {:?}",
                uninterruptible()
            ),
        )?;
        crate::volume_exiting::let_go_while_its_monitor_exits(&engine, bound).await
    })
}

/// Restores `sandbox`'s file lazily, stalls its origin, has the guest read
/// the file until the origin holds a read, and kills the sandbox: the kill
/// settles within the kernel's bound, with the read still held.
async fn stalled_then_killed(sandbox: &dyn Sandbox, faulty: &Faulty) -> Result<(), Failed> {
    restored(sandbox).await?;
    faulty.stall();
    let reading = sandbox.agent().spawn(&shell(READ_FILE)).await?;
    faulty.holds_a_read().await?;
    let killed = tokio::time::timeout(hung_task_timeout()?, sandbox.kill()).await;
    drop(reading);
    expect(
        matches!(killed, Ok(Killed::Settled)),
        "a kill settles while the origin still holds the read",
    )
}
