//! The volume as the disk a layer serves, and as a volume cut again: each
//! request answered on the calling thread, a grow, and a chunk size that is
//! the saved generation's, never the runner's.

use std::sync::Arc;

use af_chunk_store::{BLOCK_BYTES, BlockMap, ChunkBytes};

use super::sources::Sealed;
use super::{CHUNK, CHUNKS, Disk, filled, fresh};
use crate::disk::{Completed, DiskBackend, Request, Status, Submitted, answered};

/// The completion of `request`, which the volume answers at once.
fn served(disk: &Disk, token: u32, request: Request) -> Completed {
    match disk.volume.submit(token, request) {
        Submitted::Done(completed) => completed,
        Submitted::Pending => unreachable!("the volume keeps no request"),
    }
}

/// A layer's requests are the volume's reads, writes and flushes: a write
/// reads back through the request's own buffer, a synced write and a flush
/// each reach the host's disk, and the volume keeps no request to hand
/// back. A discard is refused, as is a request past the volume's end, and
/// neither changes what a save reads.
#[test]
fn a_layers_requests_are_answered_on_the_calling_thread() {
    let disk = Disk::new();
    let out = Request::Out {
        offset: BLOCK_BYTES - 2,
        buf: b"over".to_vec(),
        sync: true,
    };
    let unsynced = Request::Out {
        offset: 0,
        buf: b"in".to_vec(),
        sync: false,
    };
    let read = Request::In {
        offset: BLOCK_BYTES - 2,
        buf: vec![0; 4],
    };

    assert_eq!(served(&disk, 1, out).status, Status::Done);
    assert_eq!(served(&disk, 2, unsynced).status, Status::Done);
    let done = answered(&*disk.volume, 3, read);
    assert_eq!(served(&disk, 4, Request::Flush).status, Status::Done);

    let expected = Request::In {
        offset: BLOCK_BYTES - 2,
        buf: b"over".to_vec(),
    };
    assert_eq!(
        (done.token, done.status, done.request),
        (3, Status::Done, expected)
    );
    assert_eq!(
        disk.volume.counted().flushes,
        2,
        "the synced write and the flush"
    );
    let mut kept = Vec::new();
    disk.volume.completions(&mut kept);
    assert!(kept.is_empty() && disk.volume.signal().count() == 0);
    let discard = Request::Discard {
        offset: 0,
        len: BLOCK_BYTES,
    };
    assert_eq!(served(&disk, 5, discard).status, Status::Failed);
    let past = Request::In {
        offset: CHUNKS * BLOCK_BYTES,
        buf: vec![0; 1],
    };
    assert_eq!(served(&disk, 6, past).status, Status::Failed);
    let quiesce = disk.volume.switch(None).unwrap();
    disk.volume.release(&quiesce, Some(&fresh())).unwrap();
    let first = super::patched(vec![0; CHUNK], 0, b"in");
    let first = super::patched(first, CHUNK - 2, b"ov");
    assert!(disk.chunk(0) == first, "the refused requests wrote nothing");
    DiskBackend::flush(&*disk.volume).unwrap();
    disk.volume.detached();
    assert!(disk.volume.closed(), "a disk no server answers ends closed");
    assert_eq!(served(&disk, 7, Request::Flush).status, Status::Failed);
}

/// A grown volume tells its layer its new length, holds zeros in what it
/// gained, and counts none of that as written; a grow that would shorten
/// it, or one while a save still reads it, is refused.
#[test]
fn a_grown_volume_holds_zeros_no_save_reads_as_written() {
    let disk = Disk::new();
    let volume = &disk.volume;
    let info = volume.disk_info();
    assert_eq!(info.capacity_bytes, CHUNKS * BLOCK_BYTES);
    assert!(!info.read_only && info.discard_alignment_bytes == BLOCK_BYTES);
    let saved = volume.switch(None).unwrap();
    assert!(
        volume.resize_grow((CHUNKS + 2) * BLOCK_BYTES).is_err(),
        "held"
    );
    let generation = fresh();
    volume.release(&saved, Some(&generation)).unwrap();

    let grown = volume.resize_grow((CHUNKS + 2) * BLOCK_BYTES).unwrap();

    assert_eq!(grown.capacity_bytes, (CHUNKS + 2) * BLOCK_BYTES);
    assert_eq!(disk.chunk(CHUNKS + 1), vec![0; CHUNK]);
    volume.write((CHUNKS + 1) * BLOCK_BYTES, b"new").unwrap();
    let delta = volume.switch(Some(&generation)).unwrap();
    assert_eq!(delta.chunks(), [CHUNKS + 1], "only what was written since");
    volume.release(&delta, None).unwrap();
    let shorter = volume.resize_grow(BLOCK_BYTES).unwrap_err();
    assert!(shorter.to_string().contains("cannot be made"), "{shorter}");
    volume.grow((CHUNKS + 2) * BLOCK_BYTES).unwrap();
}

/// A volume whose length is no whole number of chunks saves its short last
/// chunk again once a grow has lengthened it.
#[test]
fn a_short_last_chunk_a_grow_lengthens_is_saved_again() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("workspace.img");
    let short = BLOCK_BYTES + 512;
    std::fs::File::create(&path)
        .unwrap()
        .set_len(short)
        .unwrap();
    let volume = crate::Volume::open(&path, ChunkBytes::default()).unwrap();
    let generation = fresh();
    let saved = volume.switch(None).unwrap();
    volume.release(&saved, Some(&generation)).unwrap();

    volume.grow(short + 512).unwrap();

    let delta = volume.switch(Some(&generation)).unwrap();
    assert_eq!(delta.chunks(), [1], "the chunk that was short");
    assert_eq!(delta.chunk_bytes(), BLOCK_BYTES);
}

/// A restored volume is cut the way its generation was saved, whatever it
/// was opened with: a generation saved in quarter chunks is read a quarter
/// chunk at a time, and the first save after it names quarter chunks. Cut
/// again by hand, every chunk counts as written, and a volume that still
/// reads its generation, or holds a quiesce, is not cut.
#[test]
fn a_restored_volume_keeps_the_chunk_size_its_generation_was_saved_with() {
    let disk = Disk::new();
    let source = Arc::new(Sealed::default());
    let quarter = ChunkBytes::new(BLOCK_BYTES / 4).unwrap();
    let mut map = BlockMap::cut(quarter);
    let saved: Vec<u8> = filled(0x51).into_iter().take(CHUNK / 4).collect();
    map.set(5, source.store(&saved));
    assert_eq!(disk.volume.chunk_bytes(), ChunkBytes::default());

    let id = disk.restore(map, Arc::<Sealed>::clone(&source));

    assert_eq!(disk.volume.chunk_bytes(), quarter);
    let mut read = vec![0xEE; CHUNK / 2];
    disk.volume.read(BLOCK_BYTES, &mut read).unwrap();
    let (zeros, fetched) = read.split_at(CHUNK / 4);
    assert!(zeros == vec![0; CHUNK / 4], "chunk 4 holds zeros");
    assert!(fetched == saved, "chunk 5 is fetched");
    assert_eq!(disk.volume.counted().fetched, 1);
    assert!(
        disk.volume.cut(ChunkBytes::default()).is_err(),
        "still reading"
    );
    disk.volume.write(BLOCK_BYTES, b"w").unwrap();
    let delta = disk.volume.switch(Some(&id)).unwrap();
    assert_eq!(
        (delta.chunks(), delta.chunk_bytes()),
        (&[4][..], BLOCK_BYTES / 4)
    );
    assert_eq!(delta.bytes(), BLOCK_BYTES / 4);
    disk.runtime.block_on(disk.volume.fill()).unwrap();
    assert!(
        disk.volume.cut(ChunkBytes::default()).is_err(),
        "a quiesce is held"
    );
    disk.volume.release(&delta, None).unwrap();

    disk.volume.cut(quarter).unwrap();
    disk.volume.cut(ChunkBytes::default()).unwrap();

    assert_eq!(disk.volume.chunk_bytes(), ChunkBytes::default());
    let whole = disk.volume.switch(Some(&id)).unwrap();
    assert!(whole.parent().is_none(), "a volume cut again saves whole");
    assert_eq!(whole.chunks().len(), usize::try_from(CHUNKS).unwrap());
}

/// A source that never answers.
#[derive(Debug)]
struct Stalled;

#[async_trait::async_trait]
impl af_chunk_store::ChunkSource for Stalled {
    async fn tree(
        &self,
        _id: &af_core::id::Uuid7,
    ) -> af_chunk_store::Result<af_chunk_store::Stored> {
        std::future::pending().await
    }

    async fn read(&self, _object: &str) -> af_chunk_store::Result<zeroize::Zeroizing<Vec<u8>>> {
        std::future::pending().await
    }
}

/// A request waiting on a source that stalls fails the moment its disk is
/// told no server answers it, and every request after it fails at once: a
/// stalled source holds no monitor in a read past the end of its sandbox.
/// A restore opens the volume again.
#[test]
fn a_request_waiting_on_a_stalled_source_fails_when_its_disk_ends() {
    let disk = Disk::new();
    let mut map = BlockMap::default();
    map.set(2, "stalled".to_owned());
    disk.restore(map, Arc::new(Stalled));
    let volume = Arc::clone(&disk.volume);
    let reader = std::thread::spawn(move || volume.read(2 * BLOCK_BYTES, &mut [0; 8]));
    // No chunk arrives, so the reader is parked on its source by now or
    // finds the volume ended when it gets there: either way it fails.
    std::thread::sleep(std::time::Duration::from_millis(50));

    disk.volume.detached();

    let read = reader.join().unwrap();
    assert!(read.is_err_and(|refused| refused.is_closed()));
    assert!(disk.volume.read(2 * BLOCK_BYTES, &mut [0; 8]).is_err());
    assert_eq!(disk.volume.counted().fetched, 0);
    let source = Arc::new(Sealed::default());
    disk.restore(BlockMap::default(), Arc::<Sealed>::clone(&source));
    assert!(!disk.volume.ended(), "a restored volume serves again");
    assert!(disk.chunk(2) == vec![0; CHUNK]);
}
