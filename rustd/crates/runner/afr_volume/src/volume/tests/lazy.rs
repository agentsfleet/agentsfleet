//! A restored volume reads only the chunks it is asked for.

use std::sync::Arc;

use af_chunk_store::{BLOCK_BYTES, BlockMap, ChunkSource, ChunkStore as _, MemoryStore};
use zeroize::Zeroizing;

use super::sources::Sealed;
use super::{CHUNK, CHUNKS, Disk, filled, fresh, patched};

/// A sealed generation whose chunk `index` holds that many, for each index.
fn generation(source: &Sealed, chunks: &[u64]) -> BlockMap {
    chunks
        .iter()
        .map(|index| (*index, source.store(&filled(u8::try_from(*index).unwrap()))))
        .collect()
}

/// A read fetches the one chunk it lands in, once; a chunk the generation
/// leaves out reads as zeros with nothing fetched; and the chunks never read
/// are never fetched.
#[test]
fn a_read_miss_fetches_one_checked_chunk_and_no_more() {
    let disk = Disk::new();
    let source = Arc::new(Sealed::default());
    let map = generation(&source, &[1, 2, 5]);
    disk.volume
        .write(BLOCK_BYTES, b"written before the restore")
        .unwrap();

    disk.restore(map, Arc::<Sealed>::clone(&source));
    let mut within = [0xEE_u8; 9];
    disk.volume.read(2 * BLOCK_BYTES + 77, &mut within).unwrap();
    disk.volume
        .read(2 * BLOCK_BYTES + 4096, &mut within)
        .unwrap();

    assert_eq!(within, [2; 9]);
    assert_eq!(disk.volume.counted().fetched, 1);
    assert_eq!(source.reads(), 1, "one object for the one chunk read");
    assert_eq!(disk.chunk(0), filled(0), "a chunk left out holds zeros");
    assert_eq!(source.reads(), 1, "and costs no fetch");
    assert_eq!(
        disk.chunk(1),
        filled(1),
        "the local write before it is gone"
    );
    assert_eq!((disk.volume.counted().fetched, source.reads()), (2, 2));
}

/// A write of part of a chunk still at its generation fetches it first, so
/// the rest of the chunk reads as saved; a write of the whole of one fetches
/// nothing.
#[test]
fn a_partial_write_fetches_its_chunk_and_a_whole_one_does_not() {
    let disk = Disk::new();
    let source = Arc::new(Sealed::default());
    disk.restore(generation(&source, &[3, 4]), Arc::<Sealed>::clone(&source));

    disk.volume.write(3 * BLOCK_BYTES + 5, b"part").unwrap();
    disk.volume.write(4 * BLOCK_BYTES, &filled(0x44)).unwrap();

    assert_eq!(disk.chunk(3), patched(filled(3), 5, b"part"));
    assert_eq!(disk.chunk(4), filled(0x44));
    assert_eq!(source.reads(), 1, "only the chunk written in part");
}

/// A fill fetches every chunk still at its generation, lets the generation
/// go, and leaves a later read nothing to fetch.
#[test]
fn a_fill_fetches_every_chunk_and_lets_the_generation_go() {
    let disk = Disk::new();
    let source = Arc::new(Sealed::default());
    let named: Vec<u64> = (0..CHUNKS).filter(|index| index % 2 == 1).collect();
    disk.restore(generation(&source, &named), Arc::<Sealed>::clone(&source));
    assert_eq!(disk.chunk(7), filled(7));

    disk.runtime.block_on(disk.volume.fill()).unwrap();
    disk.runtime.block_on(disk.volume.fill()).unwrap();

    assert_eq!(source.reads(), 6);
    assert_eq!(disk.volume.counted().fetched, 6);
    assert_eq!(Arc::strong_count(&source), 1, "the generation was let go");
    for index in 0..CHUNKS {
        let expected = if index % 2 == 1 {
            u8::try_from(index).unwrap()
        } else {
            0
        };
        assert_eq!(disk.chunk(index), filled(expected));
    }
    assert_eq!(source.reads(), 6);
}

/// A generation staged whole is fetched before it is adopted, and reads
/// nothing after; a volume one chunk longer than a whole number of chunks
/// takes its short last chunk.
#[test]
fn a_generation_staged_whole_reads_every_chunk_before_it_is_adopted() {
    let disk = Disk::new();
    let store = MemoryStore::default();
    let id = fresh();
    disk.runtime.block_on(async {
        let mut publication = store.publish(&id, None).await.unwrap();
        for index in [0_u64, 6, 11] {
            let change = af_chunk_store::Change::Chunk {
                key: af_chunk_store::ChunkKey::Block {
                    index,
                    chunk_bytes: BLOCK_BYTES,
                },
                bytes: Zeroizing::new(filled(0x60 + u8::try_from(index).unwrap())),
            };
            publication.add(change).await.unwrap();
        }
        publication.commit().await.unwrap();
    });
    let map = disk.runtime.block_on(store.blocks(&id)).unwrap().map;
    disk.volume.write(BLOCK_BYTES, &filled(1)).unwrap();

    let staged = disk
        .runtime
        .block_on(disk.volume.stage_whole(id.clone(), &map, &store))
        .unwrap();
    assert_eq!(disk.chunk(1), filled(1), "staging changes nothing");
    assert_eq!(store.reads(), 3);
    disk.volume.adopt(staged).unwrap();

    assert_eq!(disk.chunk(6), filled(0x66));
    assert_eq!(disk.chunk(1), filled(0), "what was written before is gone");
    assert_eq!(store.reads(), 3, "nothing is fetched after");
    assert_eq!(disk.volume.counted().fetched, 0);
    let delta = disk.volume.switch(Some(&id)).unwrap();
    assert!(delta.chunks().is_empty(), "nothing is written since it");
    assert_eq!(delta.parent(), Some(&id));
    let source: Arc<dyn ChunkSource> = Arc::new(store);
    assert_eq!(CHUNK, usize::try_from(BLOCK_BYTES).unwrap());
    drop(source);
}
