//! A save uploads only the chunks the daemon holds no bytes for, in batches
//! bounded by what they store as, reading each file chunk a second time from
//! the quiesce.

#![expect(
    clippy::unwrap_used,
    reason = "test target: a fixture that cannot be built is a broken test"
)]

use std::fs::{self, File};
use std::sync::Arc;

use af_wire::durable_task::{
    CHECKPOINT_BATCH, CheckpointCipher, CheckpointObject, CheckpointObjectStatus,
    CheckpointPlaintext,
};
use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::Object;
use super::catalog::Catalog;
use super::files::{CHUNK, Workspace};
use super::tree::{ChangeSource, Tree};
use super::uploads::{Publisher, publish};
use crate::test_support::detail;

/// A daemon that holds bytes for no chunk and accepts every batch, noting how
/// many chunks each batch carried.
#[derive(Default)]
struct Empty {
    batches: Vec<usize>,
}

impl Publisher for Empty {
    fn register(
        &mut self,
        descriptors: Vec<CheckpointPlaintext>,
    ) -> impl Future<Output = crate::Result<Vec<Object>>> {
        let objects = descriptors
            .into_iter()
            .enumerate()
            .map(|(index, plaintext)| {
                Object::from(CheckpointObject {
                    object_id: format!("019f0000-0000-7000-8000-{index:012}"),
                    repository: String::new(),
                    plaintext,
                    status: CheckpointObjectStatus::Missing,
                    cipher: CheckpointCipher::Plain,
                    nonce: None,
                    data_key: None,
                    ciphertext_sha256: None,
                    ciphertext_length: None,
                    transfer: None,
                })
            });
        std::future::ready(Ok(objects.collect()))
    }

    fn registered(&mut self, _objects: &[Object], _total: usize) -> impl Future<Output = ()> {
        std::future::ready(())
    }

    fn upload_batch(
        &mut self,
        pending: Vec<(Object, Zeroizing<Vec<u8>>)>,
    ) -> impl Future<Output = crate::Result<Vec<String>>> {
        self.batches.push(pending.len());
        let accepted = pending
            .into_iter()
            .map(|(object, _bytes)| object.object_id.clone());
        std::future::ready(Ok(accepted.collect()))
    }
}

/// A quiesce that no longer has any change to read.
struct Drained;

impl ChangeSource for Drained {
    fn changes(&self) -> BoxStream<'_, crate::Result<af_chunk_store::Change>> {
        stream::empty().boxed()
    }
}

/// A catalog of the tree at `root`.
fn catalog_of(root: &std::path::Path) -> Catalog {
    Catalog::build(
        Some(&Arc::new(Workspace::open(root).unwrap())),
        Zeroizing::new(Vec::new()),
        Vec::new(),
        &CancellationToken::new(),
    )
    .unwrap()
}

#[tokio::test]
async fn chunks_past_one_batch_of_stored_bytes_go_in_the_next() {
    let root = tempfile::tempdir().unwrap();
    // Five chunks of a whole chunk each, apart by their first byte; the rest
    // is a hole, so the files cost the test no disk.
    for index in 0..5_u8 {
        let file = root.path().join(format!("file-{index}"));
        fs::write(&file, [index]).unwrap();
        File::options()
            .write(true)
            .open(&file)
            .unwrap()
            .set_len(CHUNK)
            .unwrap();
    }
    let catalog = catalog_of(root.path());
    let tree = Tree::new(root.path().to_owned(), CancellationToken::new());
    let mut daemon = Empty::default();

    let published = publish(&mut daemon, &catalog, Some(&tree)).await.unwrap();

    assert_eq!(daemon.batches, [4, 1], "four fill a batch; the fifth waits");
    assert_eq!(published.uploaded.len(), 5);
}

#[tokio::test]
async fn small_chunks_past_the_daemons_count_go_in_the_next_batch() {
    let root = tempfile::tempdir().unwrap();
    // Three hundred one-line files, each its own chunk and far under one
    // batch of stored bytes: only the count bounds them.
    for index in 0..300_u16 {
        fs::write(root.path().join(format!("file-{index}")), index.to_string()).unwrap();
    }
    let catalog = catalog_of(root.path());
    let tree = Tree::new(root.path().to_owned(), CancellationToken::new());
    let mut daemon = Empty::default();

    let capture = af_core::test_util::trace::Capture::install();
    let published = publish(&mut daemon, &catalog, Some(&tree)).await.unwrap();

    let events = capture.events();
    let measured = events
        .iter()
        .find(|seen| seen.field("event") == Some("checkpoint_upload_measured"))
        .unwrap();
    for (field, value) in [
        ("objects", "300"),
        ("uploaded", "300"),
        ("reused", "0"),
        ("batches", "2"),
    ] {
        assert_eq!(measured.field(field), Some(value), "{field}");
    }
    drop(capture);
    assert_eq!(
        daemon.batches,
        [CHECKPOINT_BATCH, 300 - CHECKPOINT_BATCH],
        "a batch never carries more chunks than the daemon accepts in one upload"
    );
    assert_eq!(published.uploaded.len(), 300);
}

#[tokio::test]
async fn a_chunk_the_second_read_no_longer_finds_fails_the_save_unsent() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("file"), b"bytes").unwrap();
    let catalog = catalog_of(root.path());
    let mut daemon = Empty::default();

    let refused = publish(&mut daemon, &catalog, Some(&Drained)).await;

    assert_eq!(
        detail(&refused),
        Some("checkpoint chunk vanished before its upload")
    );
    assert!(daemon.batches.is_empty(), "nothing was sent");
}
