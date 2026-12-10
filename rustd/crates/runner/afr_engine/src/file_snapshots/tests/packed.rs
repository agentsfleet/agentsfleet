//! Packed files restore as their slices of the bundle they share: the bundle
//! is read once for the files beside it, and a slice that reaches past its
//! bundle lands nothing.

use std::collections::BTreeMap;
use std::sync::{Mutex, PoisonError};

use af_chunk_store::{ChunkSource, Resolved, Stored};
use af_core::id::Uuid7;
use af_wire::durable_task::{CheckpointContent, CheckpointEntry, CheckpointFile};
use zeroize::Zeroizing;

use super::guest::Guest;
use super::{file, ours};
use crate::engine::{SnapshotFormat, SnapshotRef, fresh_sandbox_id};
use crate::file_snapshots::restore_workspace;

/// Two small files side by side, as one bundle holds them.
const BUNDLE: &[u8] = b"hello world!";

/// A source of one tree and the objects it names, recording each read.
#[derive(Debug, Default)]
struct Held {
    tree: Resolved,
    objects: BTreeMap<String, Vec<u8>>,
    reads: Mutex<Vec<String>>,
}

impl Held {
    fn of(entries: Vec<CheckpointEntry>) -> Self {
        let mut tree = Resolved::default();
        for entry in entries {
            tree.apply(entry).unwrap();
        }
        let objects = [("B1", BUNDLE), ("C", b"chunk".as_slice())]
            .into_iter()
            .map(|(id, bytes)| (id.to_owned(), bytes.to_vec()))
            .collect();
        Self {
            tree,
            objects,
            ..Self::default()
        }
    }

    fn reads(&self) -> Vec<String> {
        self.reads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

#[async_trait::async_trait]
impl ChunkSource for Held {
    async fn tree(&self, _id: &Uuid7) -> af_chunk_store::Result<Stored> {
        Ok(Stored {
            generation: 1,
            tree: self.tree.clone(),
        })
    }

    async fn read(&self, object: &str) -> af_chunk_store::Result<Zeroizing<Vec<u8>>> {
        self.reads
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(object.to_owned());
        let bytes = self.objects.get(object).cloned().unwrap_or_default();
        Ok(Zeroizing::new(bytes))
    }
}

fn packed(path: &str, offset: u32, length: u32) -> CheckpointEntry {
    CheckpointEntry::File(CheckpointFile {
        path: path.to_owned(),
        executable: false,
        size: u64::from(length),
        content: CheckpointContent::Packed {
            bundle_object_id: "B1".to_owned(),
            offset,
            length,
        },
        tier: af_wire::durable_task::CheckpointTier::Required,
    })
}

fn chunked(path: &str) -> CheckpointEntry {
    CheckpointEntry::File(CheckpointFile {
        path: path.to_owned(),
        executable: true,
        size: 5,
        content: CheckpointContent::Chunked {
            objects: vec!["C".to_owned()],
        },
        tier: af_wire::durable_task::CheckpointTier::Required,
    })
}

fn snapshot() -> SnapshotRef {
    SnapshotRef::new(fresh_sandbox_id(), ours(), 1, SnapshotFormat::Files)
}

/// Three packed files and a chunked one between them: the bundle is read
/// once, each packed file lands as its slice, and the chunked one as its
/// chunk.
#[tokio::test]
async fn packed_files_land_as_their_slices_of_one_bundle_read() {
    let source = Held::of(vec![
        packed("a", 0, 5),
        packed("b", 5, 7),
        chunked("c"),
        packed("d", 6, 5),
    ]);
    let spools = tempfile::tempdir().unwrap();
    let guest = Guest::default();

    restore_workspace(&guest, spools.path(), &snapshot(), &source)
        .await
        .unwrap();

    assert_eq!(source.reads(), ["B1", "C"]);
    assert!(
        std::fs::read_dir(spools.path()).unwrap().next().is_none(),
        "streaming restore writes zero host tar spool files"
    );
    let held = guest.held();
    assert_eq!(held.nodes.get("a"), Some(&file(b"hello", false)));
    assert_eq!(held.nodes.get("b"), Some(&file(b" world!", false)));
    assert_eq!(held.nodes.get("c"), Some(&file(b"chunk", true)));
    assert_eq!(held.nodes.get("d"), Some(&file(b"world", false)));
}

/// A slice reaching one byte past its bundle refuses the restore as invalid
/// data, and nothing lands.
#[tokio::test]
async fn test_a_slice_past_its_bundle_is_refused() {
    let length = u32::try_from(BUNDLE.len()).unwrap();
    let source = Held::of(vec![packed("a", 1, length)]);
    let spools = tempfile::tempdir().unwrap();
    let guest = Guest::default();

    let refused = restore_workspace(&guest, spools.path(), &snapshot(), &source)
        .await
        .unwrap_err();

    let cause = std::error::Error::source(&refused)
        .and_then(|cause| cause.downcast_ref::<std::io::Error>())
        .map(|cause| (cause.kind(), cause.to_string()));
    let past = "a packed file reaches past the end of its bundle".to_owned();
    assert_eq!(cause, Some((std::io::ErrorKind::InvalidData, past)));
    let held = guest.held();
    assert_eq!((held.nodes.len(), held.imported.len()), (0, 0));
}
