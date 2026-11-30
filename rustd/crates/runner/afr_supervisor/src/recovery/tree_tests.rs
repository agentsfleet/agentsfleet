//! A tree on the host read as a save's changes: every entry in path order,
//! each file's chunks right after it, and an end that is never a silent short
//! read.

#![expect(
    clippy::unwrap_used,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use std::fs;
use std::path::Path;

use af_chunk_store::{Change, ChunkKey};
use futures_util::StreamExt as _;
use tokio_util::sync::CancellationToken;

use super::{ChangeSource as _, Tree, walk};
use crate::recovery::files::Workspace;
use crate::recovery::names::EveryNameItsOwnFile;
use crate::test_support::detail;

/// A directory holding the file `dir/one` of one byte, then the file `two`.
fn planted() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fs::create_dir(root.path().join("dir")).unwrap();
    fs::write(root.path().join("dir/one"), b"1").unwrap();
    fs::write(root.path().join("two"), b"2").unwrap();
    root
}

/// What each change of `tree` is, by path and kind: an entry, or a file's chunk.
fn named(change: &Change) -> String {
    match change {
        Change::Entry(entry) => format!("entry {}", entry.path()),
        Change::Chunk {
            key: ChunkKey::File { path, index },
            ..
        } => format!("chunk {path}#{index}"),
    }
}

/// Walks `root` until `emit` answers that nothing reads on, handing it each
/// change, and answers what the walk ended with and what it emitted.
fn walked(
    root: &Path,
    stop: &CancellationToken,
    mut emit: impl FnMut(&Change, usize) -> bool,
) -> (crate::Result<()>, Vec<String>) {
    let workspace = Workspace::open(root).unwrap();
    let mut seen = Vec::new();
    let ended = walk(&workspace, stop, &mut EveryNameItsOwnFile, &mut |change| {
        seen.push(named(&change));
        Ok(emit(&change, seen.len()))
    });
    (ended, seen)
}

#[tokio::test]
async fn a_tree_reads_each_entry_then_its_chunks_in_path_order() {
    let root = planted();

    let read: Vec<_> = Tree::new(root.path().to_owned(), CancellationToken::new())
        .changes()
        .map(|change| named(&change.unwrap()))
        .collect()
        .await;

    assert_eq!(
        read,
        [
            "entry dir",
            "entry dir/one",
            "chunk dir/one#0",
            "entry two",
            "chunk two#0"
        ]
    );
}

#[test]
fn a_walk_stops_without_error_once_its_reader_reads_no_more() {
    let root = planted();
    for (stops_at, expected) in [
        (1, vec!["entry dir"]),
        (3, vec!["entry dir", "entry dir/one", "chunk dir/one#0"]),
    ] {
        let (ended, seen) = walked(root.path(), &CancellationToken::new(), |_change, count| {
            count < stops_at
        });

        assert!(ended.is_ok(), "{ended:?}");
        assert_eq!(seen, expected, "stopped after {stops_at}");
    }
}

#[test]
fn a_walk_cancelled_between_entries_or_before_a_files_chunks_is_refused() {
    let root = planted();
    for (cancelled_after, expected, seen_before) in [
        (1, "checkpoint inventory cancelled", vec!["entry dir"]),
        (
            2,
            "checkpoint hashing cancelled",
            vec!["entry dir", "entry dir/one"],
        ),
    ] {
        let stop = CancellationToken::new();
        let (ended, seen) = walked(root.path(), &stop, |_change, count| {
            if count == cancelled_after {
                stop.cancel();
            }
            true
        });

        assert_eq!(detail(&ended), Some(expected), "{ended:?}");
        assert_eq!(seen, seen_before);
    }
}

/// A walk that cannot even open its tree ends the stream with that failure,
/// where a clean end would read as an empty tree.
#[tokio::test]
async fn a_walk_that_fails_ends_the_stream_with_its_failure() {
    let root = tempfile::tempdir().unwrap();
    let tree = Tree::new(root.path().join("absent"), CancellationToken::new());

    let read: Vec<_> = tree.changes().collect().await;

    assert_eq!(read.len(), 1, "{read:?}");
    let failure = read.into_iter().next().unwrap().unwrap_err();
    assert!(
        matches!(failure.kind(), crate::error::ErrorKind::Io { .. }),
        "{failure:?}"
    );
}
