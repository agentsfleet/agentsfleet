#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

//! The volume's rules, proved over a file in a scratch directory and sources
//! held in memory: no kernel serves it here.

use std::sync::Arc;

use af_chunk_store::{BLOCK_BYTES, BlockMap, ChunkBytes, ChunkSource};
use af_core::id::Uuid7;
use tokio::runtime::Runtime;

use super::Volume;

mod disk;
mod lazy;
mod refused;
mod save;
mod sources;

/// One chunk's length, as a buffer's: the one chunk size, which fits a
/// buffer on every host these tests run on.
#[expect(
    clippy::cast_possible_truncation,
    reason = "a chunk is at most one object's bound, far under a buffer's"
)]
const CHUNK: usize = BLOCK_BYTES as usize;
/// How many chunks the tests' volume is.
const CHUNKS: u64 = 12;

/// A volume of [`CHUNKS`] chunks of zeros in a scratch directory, and the
/// runtime its reads wait on.
struct Disk {
    volume: Arc<Volume>,
    runtime: Runtime,
    _dir: tempfile::TempDir,
}

impl Disk {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workspace.img");
        std::fs::File::create(&path)
            .unwrap()
            .set_len(CHUNKS * BLOCK_BYTES)
            .unwrap();
        Self {
            volume: Arc::new(Volume::open(&path, ChunkBytes::default()).unwrap()),
            runtime: tokio::runtime::Builder::new_multi_thread()
                .worker_threads(1)
                .build()
                .unwrap(),
            _dir: dir,
        }
    }

    /// Restores the volume to `map`, read lazily from `source`.
    fn restore(&self, map: BlockMap, source: Arc<dyn ChunkSource>) -> Uuid7 {
        let id = fresh();
        let _entered = self.runtime.enter();
        let staged = self.volume.stage_lazy(id.clone(), map, source).unwrap();
        self.volume.adopt(staged).unwrap();
        id
    }

    /// The whole of chunk `index`, as the device reads it.
    fn chunk(&self, index: u64) -> Vec<u8> {
        let mut chunk = vec![0xEE; CHUNK];
        self.volume.read(index * BLOCK_BYTES, &mut chunk).unwrap();
        chunk
    }
}

fn fresh() -> Uuid7 {
    af_crypto::entropy::Entropy::new()
        .uuid7(af_core::clock::now())
        .unwrap()
}

/// A chunk of `byte`.
fn filled(byte: u8) -> Vec<u8> {
    vec![byte; CHUNK]
}

/// `chunk` with `bytes` written at `at`.
fn patched(mut chunk: Vec<u8>, at: usize, bytes: &[u8]) -> Vec<u8> {
    chunk.splice(at..at + bytes.len(), bytes.iter().copied());
    chunk
}

/// A generation that names `object` as chunk `index` and nothing else.
fn one(index: u64, object: String) -> BlockMap {
    std::iter::once((index, object)).collect()
}

/// A write that spans two chunks reads back whole, marks both written, and a
/// flush is counted; a request past the volume's end is refused and changes
/// nothing.
#[test]
fn a_volume_reads_back_what_was_written_across_chunks() {
    let disk = Disk::new();
    let volume = &disk.volume;
    let straddling = BLOCK_BYTES - 3;

    volume.write(straddling, b"across").unwrap();
    volume.flush().unwrap();

    let mut read = [0_u8; 6];
    volume.read(straddling, &mut read).unwrap();
    assert_eq!(&read, b"across");
    assert_eq!(volume.bytes(), CHUNKS * BLOCK_BYTES);
    assert_eq!(volume.counted().flushes, 1);
    let quiesce = volume.switch(Some(&fresh())).unwrap();
    assert_eq!(
        quiesce.chunks().len(),
        12,
        "an unknown parent saves the whole"
    );
    volume.release(&quiesce, None).unwrap();
    let past = volume.write(CHUNKS * BLOCK_BYTES - 2, b"over").unwrap_err();
    assert!(past.to_string().contains("reach past the volume"), "{past}");
    let far = volume.read(u64::MAX, &mut read).unwrap_err();
    assert_eq!(far.code(), af_core::error_code::INTERNAL_OPERATION_FAILED);
    assert!(!far.is_closed() && far.seam().is_none());
    let nowhere = std::path::Path::new("/nonexistent/volume");
    Volume::open(nowhere, ChunkBytes::default()).unwrap_err();
}
