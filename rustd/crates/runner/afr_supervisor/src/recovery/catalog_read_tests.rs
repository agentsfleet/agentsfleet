//! A save reads its changes from a quiesce, and a quiesce that misbehaves is
//! refused before anything is registered: a path listed twice, a chunk with no
//! file, chunks out of order or missing, a delta on a tree this owner does not
//! hold, a read stopped midway.

#![expect(
    clippy::unwrap_used,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use af_chunk_store::{Change, ChunkKey};
use af_core::id::Uuid7;
use af_wire::durable_task::{CheckpointContent, CheckpointEntry, CheckpointFile};
use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::catalog::Catalog;
use super::tree::ChangeSource;
use crate::test_support::detail;

/// One change a scripted quiesce yields.
#[derive(Clone)]
pub(super) enum Scripted {
    Directory(&'static str),
    Symlink(&'static str, String),
    File(&'static str, u64),
    Chunk(&'static str, u64),
}

/// A quiesce that yields `changes` in order, as a delta on `parent` when it
/// names one.
pub(super) struct Quiesce {
    changes: Vec<Scripted>,
    parent: Option<Uuid7>,
}

impl Quiesce {
    pub(super) fn of(changes: Vec<Scripted>) -> Self {
        Self {
            changes,
            parent: None,
        }
    }
}

impl ChangeSource for Quiesce {
    fn changes(&self) -> BoxStream<'_, crate::Result<Change>> {
        stream::iter(self.changes.iter().map(|scripted| {
            Ok(match scripted {
                Scripted::Directory(path) => Change::Entry(CheckpointEntry::Directory {
                    path: (*path).to_owned(),
                }),
                Scripted::Symlink(path, target) => Change::Entry(CheckpointEntry::Symlink {
                    path: (*path).to_owned(),
                    target: target.clone(),
                }),
                Scripted::File(path, size) => {
                    Change::Entry(CheckpointEntry::File(CheckpointFile {
                        path: (*path).to_owned(),
                        executable: false,
                        size: *size,
                        content: CheckpointContent::Chunked {
                            objects: Vec::new(),
                        },
                        tier: af_wire::durable_task::CheckpointTier::Required,
                    }))
                }
                Scripted::Chunk(path, index) => Change::Chunk {
                    key: ChunkKey::File {
                        path: (*path).to_owned(),
                        index: *index,
                    },
                    bytes: Zeroizing::new(b"a".to_vec()),
                },
            })
        }))
        .boxed()
    }

    fn parent(&self) -> Option<&Uuid7> {
        self.parent.as_ref()
    }
}

/// What reading `source` over no tree held, under `stop`, answers.
async fn read(source: &Quiesce, stop: &CancellationToken) -> crate::Result<Catalog> {
    Catalog::read(
        Some(source),
        Zeroizing::new(Vec::new()),
        (Vec::new(), None),
        None,
        af_wire::run::TURN_CHECKPOINT_PAGE_BYTES,
        stop,
    )
    .await
}

#[tokio::test]
async fn a_quiesce_that_misdescribes_its_files_is_refused_by_name() {
    for (changes, expected) in [
        (
            vec![Scripted::Directory("a"), Scripted::Directory("a")],
            "checkpoint path repeated",
        ),
        (
            vec![Scripted::Chunk("a", 0)],
            "checkpoint chunk names no file being read",
        ),
        (
            vec![Scripted::File("a", 1), Scripted::Chunk("b", 0)],
            "checkpoint chunk names no file being read",
        ),
        (
            vec![Scripted::File("a", 1), Scripted::Chunk("a", 1)],
            "checkpoint chunks arrived out of order",
        ),
        (
            vec![Scripted::File("a", 1), Scripted::Directory("b")],
            "checkpoint file is incomplete",
        ),
        (
            vec![Scripted::File("a", 1)],
            "checkpoint file is incomplete",
        ),
    ] {
        let refused = read(&Quiesce::of(changes), &CancellationToken::new()).await;

        assert_eq!(detail(&refused), Some(expected), "{refused:?}");
    }
}

#[tokio::test]
async fn a_quiesce_that_describes_one_file_whole_is_read() {
    let source = Quiesce::of(vec![Scripted::File("a", 1), Scripted::Chunk("a", 0)]);

    let catalog = read(&source, &CancellationToken::new()).await.unwrap();

    assert_eq!(catalog.entries.len(), 1);
    assert_eq!(catalog.chunks.len(), 1, "the small file's bundle");
    let bundle = catalog.chunks.keys().next().unwrap().clone();
    assert_eq!(
        catalog.files.get("a"),
        Some(&CheckpointContent::Packed {
            bundle_object_id: bundle,
            offset: 0,
            length: 1,
        })
    );
    assert_eq!(
        catalog.file_chunk("a", 0),
        None,
        "a packed file has no chunk"
    );
}

#[tokio::test]
async fn a_delta_on_a_generation_this_owner_does_not_hold_is_refused() {
    let held_by_nobody = af_crypto::entropy::Entropy::new()
        .uuid7(af_core::clock::now())
        .unwrap();
    let source = Quiesce {
        changes: vec![Scripted::Directory("a")],
        parent: Some(held_by_nobody),
    };

    let refused = read(&source, &CancellationToken::new()).await;

    assert_eq!(
        detail(&refused),
        Some("checkpoint delta names no generation held"),
        "{refused:?}"
    );
}

#[tokio::test]
async fn a_read_whose_save_was_stopped_ends_at_the_next_change() {
    let stop = CancellationToken::new();
    stop.cancel();
    let source = Quiesce::of(vec![Scripted::Directory("a")]);

    let refused = read(&source, &stop).await;

    assert_eq!(
        detail(&refused),
        Some("checkpoint inventory cancelled"),
        "{refused:?}"
    );
}

#[tokio::test]
async fn guest_links_are_relative_to_the_parent_and_keep_unresolved_components() {
    let stop = CancellationToken::new();
    for (path, target, expected) in [
        ("alias", "/workspace", "."),
        ("alias", "/workspace//café/日本語", "café/日本語"),
        ("report/link", "/workspace/report/", "."),
        ("report/link", "/workspace/reports/a", "../reports/a"),
        ("report/sub/link", "/workspace/report/a", "../a"),
        ("x/y/link", "/workspace/y/file", "../../y/file"),
        (
            "dir/link",
            "/workspace/dir/alias/../data/",
            "alias/../data/",
        ),
        ("dir/link", "./alias/../data", "./alias/../data"),
    ] {
        let source = Quiesce::of(vec![Scripted::Symlink(path, target.to_owned())]);
        let catalog = read(&source, &stop).await.unwrap();
        assert_eq!(
            catalog.entries.get(path),
            Some(&CheckpointEntry::Symlink {
                path: path.to_owned(),
                target: expected.to_owned(),
            }),
            "{path} -> {target}"
        );
    }
}

#[tokio::test]
async fn a_link_cannot_escape_or_cycle_through_a_retained_target() -> crate::Result<()> {
    let stop = CancellationToken::new();
    for (inherited, target) in [(".", "/workspace/a/../outside"), ("b", "/workspace/a")] {
        let base = Quiesce::of(vec![Scripted::Symlink("a", inherited.to_owned())]);
        let head = af_crypto::entropy::Entropy::new().uuid7(af_core::clock::now())?;
        let lineage = read(&base, &stop).await?.lineage(head.clone());
        let delta = Quiesce {
            changes: vec![Scripted::Symlink("b", target.to_owned())],
            parent: Some(head),
        };
        let refused = Catalog::read(
            Some(&delta),
            Zeroizing::new(Vec::new()),
            (Vec::new(), Some(&lineage)),
            None,
            af_wire::durable_task::CHECKPOINT_PAGE_BYTES,
            &stop,
        )
        .await;
        assert_eq!(detail(&refused), Some("checkpoint link graph is invalid"));
        let failure = refused.unwrap_err();
        assert!(matches!(
            failure.kind(),
            crate::error::ErrorKind::Boundary { .. }
        ));
        assert_eq!(
            failure.code(),
            af_core::error_code::INTERNAL_OPERATION_FAILED
        );
    }
    Ok(())
}
