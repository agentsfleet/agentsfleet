#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::collections::BTreeMap;
use std::error::Error as _;
use std::io;

use af_chunk_store::{Change, ChunkKey, ChunkSource as _, ChunkStore as _, MemoryStore, Resolved};
use af_wire::durable_task::{CheckpointEntry, CheckpointFile};
use tar::EntryType;
use zeroize::Zeroizing;

use super::pack;
use crate::engine::fresh_sandbox_id;

/// The tree a store saved for one executable file, `run`, with a
/// directory, a link and a removal set beside it.
async fn saved(store: &MemoryStore) -> BTreeMap<String, CheckpointEntry> {
    let id = fresh_sandbox_id();
    let mut publication = store.publish(&id, None).await.unwrap();
    let content = b"#!/bin/sh\n".to_vec();
    let run = CheckpointFile {
        path: "run".to_owned(),
        executable: true,
        size: u64::try_from(content.len()).unwrap(),
        objects: Vec::new(),
    };
    publication
        .add(Change::Entry(CheckpointEntry::File(run)))
        .await
        .unwrap();
    let key = ChunkKey::File {
        path: "run".to_owned(),
        index: 0,
    };
    let bytes = Zeroizing::new(content);
    publication.add(Change::Chunk { key, bytes }).await.unwrap();
    publication.commit().await.unwrap();
    let mut entries = store.tree(&id).await.unwrap().tree.into_entries();
    let (d, l, x) = ("d".to_owned(), "l".to_owned(), "x".to_owned());
    entries.insert(d.clone(), CheckpointEntry::Directory { path: d });
    let target = "run".to_owned();
    entries.insert(l.clone(), CheckpointEntry::Symlink { path: l, target });
    entries.insert(x.clone(), CheckpointEntry::Remove { path: x });
    entries
}

/// Each entry `packed` holds, by its path: its type and mode.
fn landed(packed: &mut std::fs::File) -> BTreeMap<String, (EntryType, u32)> {
    let mut archive = tar::Archive::new(packed);
    archive
        .entries()
        .unwrap()
        .map(|entry| {
            let entry = entry.unwrap();
            let header = entry.header();
            let path = entry.path().unwrap().to_string_lossy().into_owned();
            (path, (header.entry_type(), header.mode().unwrap()))
        })
        .collect()
}

/// A saved tree packs into the stream an import takes: each file's objects
/// read in order, its executable bit kept, and a removal packing nothing; a
/// file whose objects fall short of its size is refused.
#[tokio::test]
async fn test_a_saved_tree_packs_into_an_import_stream() {
    let store = MemoryStore::default();
    let mut entries = saved(&store).await;
    let spools = tempfile::tempdir().unwrap();

    let mut packed = pack(
        &Resolved::from(entries.clone()),
        &store,
        spools.path(),
        u64::MAX,
    )
    .await
    .unwrap();

    let landed = landed(&mut packed);
    let kinds = ["run", "d", "l"].map(|path| landed.get(path).copied());
    assert_eq!(
        kinds,
        [
            Some((EntryType::Regular, 0o755)),
            Some((EntryType::Directory, 0o755)),
            Some((EntryType::Symlink, 0o777)),
        ]
    );
    assert_eq!(landed.len(), 3);
    let short = CheckpointFile {
        path: "short".to_owned(),
        executable: false,
        size: 9,
        objects: Vec::new(),
    };
    entries.insert("short".to_owned(), CheckpointEntry::File(short));
    pack(&Resolved::from(entries), &store, spools.path(), u64::MAX)
        .await
        .unwrap_err();
}

/// A tree whose files claim one byte more than the room is refused before
/// any object is read; at exactly the room it packs.
#[tokio::test]
async fn a_tree_one_byte_past_the_room_is_refused_before_any_read() {
    let store = MemoryStore::default();
    let entries = Resolved::from(saved(&store).await);
    let spools = tempfile::tempdir().unwrap();
    let size = 10;

    let refused = pack(&entries, &store, spools.path(), size - 1)
        .await
        .unwrap_err();
    let reads = store.reads();
    let fits = pack(&entries, &store, spools.path(), size).await;

    let cause = refused
        .source()
        .and_then(|cause| cause.downcast_ref::<io::Error>());
    assert_eq!(
        cause.map(io::Error::kind),
        Some(io::ErrorKind::FileTooLarge)
    );
    assert_ne!(cause.map(ToString::to_string), Some(refused.to_string()));
    assert_eq!(reads, 0, "nothing was read for the refused tree");
    assert!(fits.is_ok(), "{fits:?}");
}
