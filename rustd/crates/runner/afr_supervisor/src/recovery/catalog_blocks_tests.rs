//! A volume's chunks in a save's manifest: listed by their place, counted
//! over the generation they are a delta on, and never beside a file.

use af_chunk_store::{Change, ChunkKey, ResolvedBlocks};
use af_core::id::Uuid7;
use af_wire::durable_task::{CHECKPOINT_PAGE_BYTES, CheckpointBlock, CheckpointEntry};
use futures_util::{StreamExt as _, stream::BoxStream};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::catalog::Catalog;
use super::lineage::Lineage;
use super::tree::ChangeSource;

const HEAD: &str = "0198f0c2-7a3e-7c1d-9b2e-000000000051";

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
                key: ChunkKey::Block { index: *index },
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

async fn read(source: &Yields, lineage: Option<&Lineage>) -> crate::Result<Catalog> {
    let stop = CancellationToken::new();
    let base = (Vec::new(), lineage);
    let history = Zeroizing::new(Vec::new());
    Catalog::read(Some(source), history, base, CHECKPOINT_PAGE_BYTES, &stop).await
}

fn blocks(catalog: &Catalog) -> crate::Result<Vec<(u64, u64)>> {
    let pages = catalog.pages(None, CHECKPOINT_PAGE_BYTES)?;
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
