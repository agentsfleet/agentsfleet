//! A volume's chunks in a save's manifest: listed by their place, counted
//! over the generation they are a delta on, and never beside a file.

use af_chunk_store::{Change, ChunkKey, ResolvedBlocks};
use af_core::id::Uuid7;
use af_wire::durable_task::{CHECKPOINT_PAGE_BYTES, CheckpointBlock, CheckpointEntry};
use futures_util::{StreamExt as _, stream::BoxStream};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::catalog::{Catalog, Retained, RetainedBlock};
use super::lineage::Lineage;
use super::lineage::tests::Bucket;
use super::tree::ChangeSource;
use super::uploads;

const HEAD: &str = "0198f0c2-7a3e-7c1d-9b2e-000000000051";
/// The size the fixture's volume is cut into.
const CUT: u64 = 1024 * 1024;

/// A quiesce's changes, each chunk from a place on named at another size.
struct Recut<'a>(&'a Yields, u64, u64);

impl ChangeSource for Recut<'_> {
    fn changes(&self) -> BoxStream<'_, crate::Result<Change>> {
        let recut = self.0.changes().map(|change| match change? {
            Change::Chunk {
                key: ChunkKey::Block { index, .. },
                bytes,
            } if index >= self.2 => Ok(Change::Chunk {
                key: ChunkKey::Block {
                    index,
                    chunk_bytes: self.1,
                },
                bytes,
            }),
            other => Ok(other),
        });
        recut.boxed()
    }

    fn parent(&self) -> Option<&Uuid7> {
        self.0.parent()
    }
}

/// A quiesce that yields what it is handed, as a delta on `parent`.
struct Yields {
    changes: Vec<(Option<u64>, Vec<u8>)>,
    parent: Option<Uuid7>,
}

impl ChangeSource for Yields {
    fn changes(&self) -> BoxStream<'_, crate::Result<Change>> {
        let changes = self.changes.iter().map(|(index, bytes)| {
            let entry = || {
                Change::Entry(CheckpointEntry::Directory {
                    path: String::from_utf8_lossy(bytes).into_owned(),
                })
            };
            let chunk = |index: &u64| Change::Chunk {
                key: ChunkKey::Block {
                    index: *index,
                    chunk_bytes: CUT,
                },
                bytes: Zeroizing::new(bytes.clone()),
            };
            Ok(index.as_ref().map_or_else(entry, chunk))
        });
        futures_util::stream::iter(changes).boxed()
    }

    fn parent(&self) -> Option<&Uuid7> {
        self.parent.as_ref()
    }
}

async fn read(source: &dyn ChangeSource, lineage: Option<&Lineage>) -> crate::Result<Catalog> {
    read_over(source, lineage, &[]).await
}

/// As [`read`], over a retained base that names a chunk of `size` at each
/// `index` of `base`.
async fn read_over(
    source: &dyn ChangeSource,
    lineage: Option<&Lineage>,
    base: &[(u64, u64)],
) -> crate::Result<Catalog> {
    let stop = CancellationToken::new();
    let blocks = base.iter().map(|(index, size)| RetainedBlock {
        index: *index,
        size: *size,
    });
    let retained = Retained {
        paths: Vec::new(),
        blocks: blocks.collect(),
        block_bytes: (!base.is_empty()).then_some(CUT),
    };
    let history = Zeroizing::new(Vec::new());
    let base = (retained, lineage);
    Catalog::read(Some(source), history, base, CHECKPOINT_PAGE_BYTES, &stop).await
}

fn blocks(catalog: &Catalog) -> crate::Result<Vec<(u64, u64)>> {
    let pages = catalog.pages(None, CHECKPOINT_PAGE_BYTES)?;
    for page in &pages {
        let named = (!page.blocks.is_empty()).then_some(CUT);
        assert_eq!(page.block_bytes, named, "a page of blocks names their size");
        garde::Validate::validate(page)?;
    }
    let listed = pages.into_iter().flat_map(|page| page.blocks);
    Ok(listed.map(|block| (block.index, block.size)).collect())
}

/// A whole save of a volume lists each chunk by its place and length, one
/// object for equal bytes, and counts them as its entries and bytes.
#[tokio::test]
async fn a_volumes_chunks_are_listed_by_their_place() -> crate::Result<()> {
    let source = Yields {
        changes: vec![
            (Some(3), vec![7; 16]),
            (Some(9), vec![7; 16]),
            (Some(4), vec![1; 5]),
        ],
        parent: None,
    };

    let catalog = read(&source, None).await?;

    assert_eq!(blocks(&catalog)?, [(3, 16), (4, 5), (9, 16)]);
    assert_eq!(catalog.chunks.len(), 2, "equal bytes are one chunk");
    assert_eq!((catalog.entry_count, catalog.logical_bytes), (3, 37));
    assert!(catalog.parent.is_none() && catalog.entries.is_empty());
    assert!(catalog.block_chunk(4).is_some() && catalog.block_chunk(5).is_none());
    Ok(())
}

/// A delta on the generation a volume was restored from lists only the
/// chunks written since, names that generation its parent, and counts the
/// generation's chunks it did not write as its own.
#[tokio::test]
async fn a_delta_lays_its_chunks_over_the_restored_generation() -> crate::Result<()> {
    let head = Uuid7::parse(HEAD)?;
    let mut restored = ResolvedBlocks::default();
    for (index, size) in [(0, 8), (3, 8)] {
        restored.apply(CheckpointBlock {
            index,
            size,
            sha256: af_core::etag::sha256_hex(&[index.to_le_bytes()[0]; 8]),
            object: HEAD.to_owned(),
        });
    }
    let lineage = Lineage::of_blocks(head.clone(), &restored, 0);
    let source = Yields {
        changes: vec![(Some(3), vec![9; 4]), (Some(5), vec![5; 2])],
        parent: Some(head.clone()),
    };

    let catalog = read(&source, Some(&lineage)).await?;

    assert_eq!(catalog.parent, Some(head));
    assert_eq!(blocks(&catalog)?, [(3, 4), (5, 2)], "only what was written");
    assert_eq!(
        (catalog.entry_count, catalog.logical_bytes),
        (3, 8 + 4 + 2),
        "chunk 0 is the parent's still, chunk 3 is replaced"
    );
    Ok(())
}

/// A quiesce yields a workspace's files or its volume's chunks: one that
/// yields both is refused, whichever comes first.
#[tokio::test]
async fn a_quiesce_of_files_and_chunks_together_is_refused() {
    for changes in [
        vec![(None, b"dir".to_vec()), (Some(1), vec![1])],
        vec![(Some(1), vec![1]), (None, b"dir".to_vec())],
    ] {
        let source = Yields {
            changes,
            parent: None,
        };
        let refused = read(&source, None).await.map(|catalog| catalog.entry_count);
        assert!(refused.is_err(), "{refused:?}");
    }
    let twice = Yields {
        changes: vec![(Some(1), vec![1]), (Some(1), vec![2])],
        parent: None,
    };
    assert!(read(&twice, None).await.is_err(), "a chunk listed twice");
}

/// A whole save laid over a retained base names zeros for each chunk the
/// base holds and the volume's map leaves out, so a restore never reads the
/// base's bytes there: one object for every such chunk of one length, its
/// bytes made by the save, and each counted in what the save resolves to.
#[tokio::test]
async fn a_whole_save_over_a_retained_base_names_zeros_for_what_it_leaves_out() -> crate::Result<()>
{
    let source = Yields {
        changes: vec![(Some(3), vec![7; 16])],
        parent: None,
    };
    let base = [(0, 16), (3, 16), (9, 5), (10, 16)];

    let catalog = read_over(&source, None, &base).await?;

    assert_eq!(blocks(&catalog)?, [(0, 16), (3, 16), (9, 5), (10, 16)]);
    assert_eq!(
        catalog.chunks.len(),
        3,
        "the data, and zeros of two lengths"
    );
    assert_eq!((catalog.entry_count, catalog.logical_bytes), (4, 53));
    assert_eq!(catalog.block_chunk(0), catalog.block_chunk(10));
    assert_ne!(catalog.block_chunk(0), catalog.block_chunk(3));
    let mut bucket = Bucket::default();
    let published = uploads::publish(&mut bucket, &catalog, Some(&source)).await?;
    bucket.matched.sort_unstable();
    assert_eq!(bucket.matched, [5, 16, 16], "zeros are uploaded as made");
    assert_eq!(published.ids.len(), 3);
    // The next save is a delta on a tree that names the zeros.
    let lineage = catalog.lineage(Uuid7::parse(HEAD)?);
    let next = Yields {
        changes: vec![(Some(9), vec![1; 5])],
        parent: Some(lineage.head().clone()),
    };
    let delta = read_over(&next, Some(&lineage), &base).await?;
    assert_eq!(blocks(&delta)?, [(9, 5)], "a delta covers nothing again");
    assert_eq!((delta.entry_count, delta.logical_bytes), (4, 53));
    Ok(())
}

/// A save of files over a base lists no chunk, so it covers none of a
/// volume's; a volume's save with no base names only what it read.
#[tokio::test]
async fn only_a_volumes_whole_save_covers_its_base() -> crate::Result<()> {
    let files = Yields {
        changes: vec![(None, b"dir".to_vec())],
        parent: None,
    };

    let catalog = read_over(&files, None, &[(0, 16)]).await?;

    assert_eq!(blocks(&catalog)?, []);
    assert_eq!(catalog.zeros().count(), 0);
    Ok(())
}

/// A volume is cut one way: a save whose chunks are of two sizes, a delta
/// of another size than the generation it is laid over, and a whole save of
/// another size than its retained base, are each refused.
#[tokio::test]
async fn chunks_of_another_size_than_their_chain_are_refused() -> crate::Result<()> {
    let head = Uuid7::parse(HEAD)?;
    let mut restored = ResolvedBlocks::default();
    assert!(restored.sized(CUT));
    restored.apply(CheckpointBlock {
        index: 0,
        size: 8,
        sha256: af_core::etag::sha256_hex(&[0; 8]),
        object: HEAD.to_owned(),
    });
    let lineage = Lineage::of_blocks(head.clone(), &restored, 0);
    let delta = Yields {
        changes: vec![(Some(3), vec![9; 4])],
        parent: Some(head),
    };
    let whole = Yields {
        changes: vec![(Some(3), vec![9; 4])],
        parent: None,
    };

    let kept = read(&delta, Some(&lineage)).await?;
    assert_eq!(blocks(&kept)?, [(3, 4)], "a delta of the chain's size");
    let recut = read(&Recut(&delta, 2 * CUT, 0), Some(&lineage)).await;
    assert!(recut.is_err(), "a delta of another size than its chain");
    let over = read_over(&Recut(&whole, 2 * CUT, 0), None, &[(0, 8)]).await;
    assert!(over.is_err(), "a whole save of another size than its base");
    let two = Yields {
        changes: vec![(Some(0), vec![1; 4]), (Some(1), vec![2; 4])],
        parent: None,
    };
    let mixed = read(&Recut(&two, 2 * CUT, 1), None).await;
    assert!(mixed.is_err(), "one save's chunks of two sizes");
    Ok(())
}
