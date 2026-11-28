//! A save fixes the written chunks at one switch and reads them after.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use af_chunk_store::{BLOCK_BYTES, BlockMap, Change, ChunkKey};
use afr_engine::{Quiesced as _, WorkspaceVolume as _, quiesce, quiesce_paused};
use afr_guest_client::{GuestAgent, Process, ProcessId, Spawn};
use bytes::Bytes;
use futures_util::TryStreamExt as _;

use super::sources::Sealed;
use super::{CHUNKS, Disk, filled, fresh, one, patched};
use crate::{BlockVolume, HostCache};

/// A guest agent, and the host's cache of its device, that count what a
/// save asks of them in the order asked, and fail the call they are told to.
#[derive(Debug, Default)]
struct Agent {
    frozen: AtomicU32,
    thawed: AtomicU32,
    flushed: AtomicU32,
    asked: Mutex<Vec<&'static str>>,
    fails: Option<&'static str>,
}

impl Agent {
    fn counted(&self) -> (u32, u32, u32) {
        let read = |count: &AtomicU32| count.load(Ordering::SeqCst);
        (read(&self.frozen), read(&self.flushed), read(&self.thawed))
    }

    /// Every call asked, in order.
    fn asked(&self) -> Vec<&'static str> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn answer(&self, call: &'static str, count: &AtomicU32) -> af_guest_wire::Result<()> {
        count.fetch_add(1, Ordering::SeqCst);
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(call);
        if self.fails == Some(call) {
            return Err(af_guest_wire::error::no_tenant_leaf());
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl HostCache for Agent {
    async fn settle(&self) -> crate::Result<()> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push("settle");
        if self.fails == Some("settle") {
            return Err(std::io::Error::other("the device would not write back").into());
        }
        Ok(())
    }
}

#[async_trait::async_trait]
impl GuestAgent for Agent {
    async fn freeze_tenant(&self) -> af_guest_wire::Result<()> {
        self.answer("freeze", &self.frozen)
    }

    async fn thaw_tenant(&self) -> af_guest_wire::Result<()> {
        self.answer("thaw", &self.thawed)
    }

    async fn flush(&self) -> af_guest_wire::Result<()> {
        self.answer("flush", &self.flushed)
    }

    async fn spawn(&self, _spawn: &Spawn) -> af_guest_wire::Result<Process> {
        Err(af_guest_wire::error::unknown_process())
    }

    async fn write(&self, _process: ProcessId, _data: Bytes) -> af_guest_wire::Result<()> {
        Err(af_guest_wire::error::unknown_process())
    }

    async fn kill(&self, _process: ProcessId) -> af_guest_wire::Result<()> {
        Err(af_guest_wire::error::unknown_process())
    }
}

/// Each change's chunk index and bytes.
fn chunks(changes: Vec<Change>) -> Vec<(u64, Vec<u8>)> {
    changes
        .into_iter()
        .map(|change| match change {
            Change::Chunk {
                key:
                    ChunkKey::Block {
                        index,
                        chunk_bytes: BLOCK_BYTES,
                    },
                bytes,
            } => (index, bytes.to_vec()),
            other => unreachable!("a volume yields only its chunks, got {other:?}"),
        })
        .collect()
}

/// After a restore, writes to chunks 3 and 9 make the save yield exactly
/// those two. Under the pause the guest is frozen, flushes once and the
/// volume switches once, and no chunk is read; the chunks are read after
/// the thaw. The scratch drive is a plain file no volume serves, so nothing
/// of it can be among them (`afr_engine_firecracker`'s `machine` tests).
#[test]
fn a_block_save_publishes_only_the_dirty_chunks() {
    let disk = Disk::new();
    let source = Arc::new(Sealed::default());
    let saved: BlockMap = (0..CHUNKS)
        .map(|index| (index, source.store(&filled(1))))
        .collect();
    let generation = disk.restore(saved, Arc::<Sealed>::clone(&source));
    disk.volume.write(3 * BLOCK_BYTES + 9, b"three").unwrap();
    disk.volume.write(9 * BLOCK_BYTES, &filled(9)).unwrap();
    let fetched = source.reads();
    let agent = Agent::default();
    let volume = BlockVolume::new(&agent, &agent, Arc::clone(&disk.volume));

    let quiesced = disk
        .runtime
        .block_on(quiesce_paused(&volume, Some(&generation)))
        .unwrap();

    let under_the_pause = disk.volume.counted();
    assert_eq!(agent.counted(), (1, 1, 1), "frozen, flushed once, thawed");
    assert_eq!(
        agent.asked(),
        ["freeze", "flush", "settle", "thaw"],
        "the guest's flush, then the host's write-back, then the switch"
    );
    assert_eq!(under_the_pause.switches, 1);
    assert_eq!(under_the_pause.chunk_reads, 0, "the pause reads no chunk");
    assert_eq!(source.reads(), fetched, "and fetches none");
    let work = volume.paused_work(&quiesced);
    assert_eq!((work.entries, work.changed_bytes), (0, 2 * BLOCK_BYTES));
    assert_eq!(volume.parent(&quiesced), Some(&generation));
    let changes: Vec<Change> = disk
        .runtime
        .block_on(volume.changes(&quiesced).try_collect())
        .unwrap();
    let third = patched(filled(1), 9, b"three");
    assert_eq!(chunks(changes), [(3, third), (9, filled(9))]);
    assert_eq!(disk.volume.counted().chunk_reads, 2);
    let committed = fresh();
    disk.runtime
        .block_on(volume.release(quiesced, Some(&committed)))
        .unwrap();
    let next = disk.volume.switch(Some(&committed)).unwrap();
    assert!(
        next.chunks().is_empty(),
        "nothing is written since the commit"
    );
    assert!(format!("{volume:?}").contains("BlockVolume"));
}

/// A chunk a quiesce fixed reads as it stood at the switch, though tenant
/// code wrote it again before the save read it; one written only after is
/// left for the next save.
#[test]
fn a_quiesce_reads_each_chunk_as_it_stood_though_written_since() {
    let disk = Disk::new();
    let base = fresh();
    let agent = Agent::default();
    let volume = BlockVolume::new(&agent, &agent, Arc::clone(&disk.volume));
    disk.volume.write(0, &filled(0xA0)).unwrap();
    let whole = disk.runtime.block_on(quiesce(&volume, None)).unwrap();
    disk.runtime
        .block_on(Box::new(whole).release(Some(&base)))
        .unwrap();
    disk.volume.write(2 * BLOCK_BYTES, &filled(0xB2)).unwrap();

    let quiesced = disk
        .runtime
        .block_on(quiesce(&volume, Some(&base)))
        .unwrap();
    disk.volume.write(2 * BLOCK_BYTES + 7, b"later").unwrap();
    disk.volume.write(2 * BLOCK_BYTES + 99, b"again").unwrap();
    disk.volume.write(5 * BLOCK_BYTES, &filled(0xC5)).unwrap();
    let changes: Vec<Change> = disk
        .runtime
        .block_on(quiesced.changes().try_collect())
        .unwrap();

    assert_eq!(
        chunks(changes),
        [(2, filled(0xB2))],
        "as it stood at the switch"
    );
    assert_eq!(quiesced.paused_work().changed_bytes, BLOCK_BYTES);
    assert_eq!(quiesced.parent(), Some(&base));
    let committed = fresh();
    disk.runtime
        .block_on(Box::new(quiesced).release(Some(&committed)))
        .unwrap();
    let next = disk.volume.switch(Some(&committed)).unwrap();
    assert_eq!(next.chunks(), [2, 5], "what was written after the switch");
}

/// A whole save leaves out each chunk of zeros and reads a chunk still at
/// its generation from there; one that does not commit leaves its chunks
/// written, so the next delta holds them.
#[test]
fn a_whole_save_leaves_out_zeros_and_an_uncommitted_one_keeps_its_writes() {
    let disk = Disk::new();
    let source = Arc::new(Sealed::default());
    let saved = one(6, source.store(&filled(6)));
    let generation = disk.restore(saved, Arc::<Sealed>::clone(&source));
    disk.volume.write(BLOCK_BYTES, &filled(0x11)).unwrap();
    disk.volume.write(4 * BLOCK_BYTES, &filled(0)).unwrap();
    let agent = Agent::default();
    let volume = BlockVolume::new(&agent, &agent, Arc::clone(&disk.volume));

    let whole = disk.runtime.block_on(quiesce(&volume, None)).unwrap();
    disk.volume.write(6 * BLOCK_BYTES, &filled(0x66)).unwrap();
    let changes: Vec<Change> = disk
        .runtime
        .block_on(whole.changes().try_collect())
        .unwrap();

    assert_eq!(whole.parent(), None);
    assert_eq!(
        chunks(changes),
        [(1, filled(0x11)), (6, filled(6))],
        "zeros are left out; the chunk at its generation is read as saved"
    );
    disk.runtime
        .block_on(Box::new(whole).release(None))
        .unwrap();
    let delta = disk.volume.switch(Some(&generation)).unwrap();
    assert_eq!(
        delta.chunks(),
        [1, 4, 6],
        "nothing committed, so all still written"
    );
    disk.volume.release(&delta, None).unwrap();
}

/// One save reads the volume at a time: a second switch, or a restore,
/// under a held quiesce is refused; so is a release of one not held, and a
/// read of its chunks.
#[test]
fn a_second_quiesce_or_a_restore_under_a_held_one_is_refused() {
    let disk = Disk::new();
    let agent = Agent::default();
    let volume = BlockVolume::new(&agent, &agent, Arc::clone(&disk.volume));
    let held = disk.volume.switch(None).unwrap();

    let second = disk.volume.switch(None).unwrap_err();
    let staged = {
        let _entered = disk.runtime.enter();
        let source = Arc::new(Sealed::default());
        disk.volume
            .stage_lazy(fresh(), BlockMap::default(), source)
            .unwrap()
    };
    let restored = disk.volume.adopt(staged).unwrap_err();
    let through = disk
        .runtime
        .block_on(quiesce_paused(&volume, None))
        .err()
        .unwrap();

    assert!(second.to_string().contains("still held"), "{second}");
    assert!(restored.to_string().contains("still held"), "{restored}");
    assert!(through.to_string().contains("still held"), "{through}");
    assert_eq!(agent.counted(), (1, 1, 1), "a refused switch still thaws");
    disk.volume.release(&held, None).unwrap();
    let released = disk.volume.release(&held, None).unwrap_err();
    assert!(
        released.to_string().contains("no such quiesce"),
        "{released}"
    );
    let unread = disk.volume.chunk(held.ticket(), 0).unwrap_err();
    assert!(unread.to_string().contains("no such quiesce"), "{unread}");
}

/// A freeze that fails is thawed and refused with nothing switched; a flush
/// that fails, in the guest or of the host's cache, thaws the leaf and
/// switches nothing either.
#[test]
fn a_freeze_or_a_flush_that_fails_switches_nothing() {
    let disk = Disk::new();
    let failing = [
        ("freeze", (1, 0, 1)),
        ("flush", (1, 1, 1)),
        ("settle", (1, 1, 1)),
    ];
    for (fails, counted) in failing {
        let agent = Agent {
            fails: Some(fails),
            ..Agent::default()
        };
        let volume = BlockVolume::new(&agent, &agent, Arc::clone(&disk.volume));

        let refused = disk.runtime.block_on(quiesce_paused(&volume, None));

        assert!(refused.is_err(), "{fails}");
        assert_eq!(agent.counted(), counted, "{fails}");
        assert_eq!(disk.volume.counted().switches, 0, "{fails}");
    }
    let stuck = Agent {
        fails: Some("thaw"),
        ..Agent::default()
    };
    let volume = BlockVolume::new(&stuck, &stuck, Arc::clone(&disk.volume));
    let unthawed = disk.runtime.block_on(quiesce_paused(&volume, None));
    assert!(unthawed.is_err(), "a quiesce whose thaw failed is dropped");
    assert!(
        disk.volume.switch(None).is_err(),
        "its switch is still held"
    );
}

/// A save's chunk that its generation refuses fails the save, as a read of
/// it fails the device.
#[test]
fn a_whole_save_over_a_refused_chunk_fails() {
    let disk = Disk::new();
    let source = Arc::new(Sealed::default());
    let object = source.store(&filled(8));
    disk.restore(one(8, object.clone()), Arc::<Sealed>::clone(&source));
    source.tamper(&object);
    let agent = Agent::default();
    let volume = BlockVolume::new(&agent, &agent, Arc::clone(&disk.volume));

    let whole = disk.runtime.block_on(quiesce(&volume, None)).unwrap();
    let read: afr_engine::Result<Vec<Change>> =
        disk.runtime.block_on(whole.changes().try_collect());

    assert!(read.is_err(), "the refused chunk fails the save");
    assert!(disk.volume.ended());
}
