#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::collections::BTreeMap;
use std::error::Error as _;
use std::io;

use af_chunk_store::{Change, ChunkKey, ChunkSource as _, ChunkStore as _, MemoryStore, Resolved};
use af_wire::durable_task::{CheckpointContent, CheckpointEntry, CheckpointFile};
use zeroize::Zeroizing;

use super::stream_into;
use crate::engine::fresh_sandbox_id;
use crate::file_snapshots::tests::guest::{Guest, Node};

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
        content: CheckpointContent::Chunked {
            objects: Vec::new(),
        },
        tier: af_wire::durable_task::CheckpointTier::Required,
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

/// A saved tree streams directly into the guest agent via `fs/import_stream`:
/// each file's objects read in order, its executable bit kept, and a removal
/// streaming nothing; a file whose objects fall short of its size is refused
/// and aborts the stream.
#[tokio::test]
async fn test_a_saved_tree_streams_directly_into_an_import_stream() {
    let store = MemoryStore::default();
    let mut entries = saved(&store).await;
    let guest = Guest::default();

    stream_into(&Resolved::from(entries.clone()), &store, &guest, u64::MAX)
        .await
        .unwrap();

    let nodes = guest.held().nodes.clone();
    assert_eq!(nodes.len(), 3);
    assert_eq!(
        nodes.get("run"),
        Some(&Node::File {
            bytes: b"#!/bin/sh\n".to_vec(),
            executable: true,
        })
    );
    assert_eq!(nodes.get("d"), Some(&Node::Directory));
    assert_eq!(nodes.get("l"), Some(&Node::Symlink("run".to_owned())));

    let short = CheckpointFile {
        path: "short".to_owned(),
        executable: false,
        size: 9,
        content: CheckpointContent::Chunked {
            objects: Vec::new(),
        },
        tier: af_wire::durable_task::CheckpointTier::Required,
    };
    entries.insert("short".to_owned(), CheckpointEntry::File(short));
    let failing = Guest::default();
    stream_into(&Resolved::from(entries), &store, &failing, u64::MAX)
        .await
        .unwrap_err();
    assert!(failing.held().nodes.is_empty());
}

/// A tree whose files claim one byte more than the room is refused before
/// any object is read; at exactly the room it streams cleanly.
#[tokio::test]
async fn a_tree_one_byte_past_the_room_is_refused_before_any_read() {
    let store = MemoryStore::default();
    let entries = Resolved::from(saved(&store).await);
    let guest = Guest::default();
    let size = 10;

    let refused = stream_into(&entries, &store, &guest, size - 1)
        .await
        .unwrap_err();
    let reads = store.reads();
    let fits = stream_into(&entries, &store, &guest, size).await;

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

/// The tree `saved` made, its `run` file claiming `size` bytes while naming
/// `objects` objects, with `directories` directories after it.
async fn claiming(store: &MemoryStore, size: u64, objects: usize, directories: usize) -> Resolved {
    let mut entries = saved(store).await;
    for entry in entries.values_mut() {
        if let CheckpointEntry::File(file) = entry {
            file.size = size;
            let object = file.objects().first().cloned().unwrap();
            file.content = CheckpointContent::Chunked {
                objects: vec![object; objects],
            };
        }
    }
    for number in 0..directories {
        let path = format!("s{number}");
        entries.insert(path.clone(), CheckpointEntry::Directory { path });
    }
    Resolved::from(entries)
}

/// A file whose objects hold more than the size it claims is refused and
/// aborts the guest stream leaving zero partial entries.
#[tokio::test]
async fn a_file_whose_objects_overrun_its_size_is_refused_and_aborts_stream() {
    let store = MemoryStore::default();
    let cases = [
        ("an object bigger than the size left", 4, 1, 0),
        ("an object with no size left for it", 0, 1, 4),
        ("objects past a size already met", 0, 6, 0),
    ];

    for (case, size, objects, directories) in cases {
        let tree = claiming(&store, size, objects, directories).await;
        let guest = Guest::default();

        let refused = stream_into(&tree, &store, &guest, u64::MAX)
            .await
            .unwrap_err();

        let cause = refused
            .source()
            .and_then(|cause| cause.downcast_ref::<io::Error>())
            .unwrap();
        assert_eq!(cause.kind(), io::ErrorKind::InvalidData, "{case}");
        assert_eq!(
            cause.to_string(),
            "a file's bytes do not add up to its size",
            "{case}"
        );
        assert!(guest.held().nodes.is_empty(), "{case}");
    }
}

/// `send_bytes` flushes pending data before holes, splits data across chunk
/// limits when a non-zero block overflows the buffer, and emits trailing holes.
#[tokio::test]
async fn send_bytes_handles_mixed_chunks_and_holes() {
    use afr_guest_client::GuestAgent as _;

    // Block size is HOLE_SCAN_BYTES (64 KiB); chunk_limit = 100 KiB ensures:
    // - 64 KiB 'A' buffered (< 100 KiB), then 64 KiB zero hole flushes pending_data before hole;
    // - 64 KiB 'B' buffered, then 64 KiB 'C' overflows chunk_limit (64+64 > 100) and flushes first;
    // - trailing 64 KiB zero hole flushes pending_data and emits the final hole.
    let block = 64 * 1024;
    let mut payload = vec![b'A'; block];
    payload.extend_from_slice(&vec![0_u8; block]);
    payload.extend_from_slice(&vec![b'B'; block]);
    payload.extend_from_slice(&vec![b'C'; block]);
    payload.extend_from_slice(&vec![0_u8; block]);

    let guest = Guest::default();
    let tid = guest.import_stream_open(".", true).await.unwrap();
    guest
        .import_stream_entry(
            tid,
            "mixed.bin",
            0o644,
            af_guest_wire::protocol::ImportEntryKind::File {
                size: payload.len() as u64,
            },
        )
        .await
        .unwrap();
    super::send_bytes(&payload, &guest, tid, 100 * 1024)
        .await
        .unwrap();
    guest.import_stream_commit(tid).await.unwrap();
    assert_eq!(
        guest.held().nodes.get("mixed.bin"),
        Some(&Node::File {
            bytes: payload,
            executable: false,
        })
    );

    // Exact chunk_limit flush branch (pending_data.len() >= chunk_limit).
    let exact = vec![b'Z'; 8192];
    let guest2 = Guest::default();
    let tid2 = guest2.import_stream_open(".", true).await.unwrap();
    guest2
        .import_stream_entry(
            tid2,
            "exact.bin",
            0o644,
            af_guest_wire::protocol::ImportEntryKind::File {
                size: exact.len() as u64,
            },
        )
        .await
        .unwrap();
    super::send_bytes(&exact, &guest2, tid2, 4096)
        .await
        .unwrap();
    guest2.import_stream_commit(tid2).await.unwrap();
    assert_eq!(
        guest2.held().nodes.get("exact.bin"),
        Some(&Node::File {
            bytes: exact,
            executable: false,
        })
    );
}

/// Packed entry whose slice length overruns the declared file size is refused.
#[tokio::test]
async fn packed_overrun_is_refused() {
    let store = MemoryStore::default();
    let base = saved(&store).await;
    let object_id = base
        .values()
        .find_map(|entry| match entry {
            CheckpointEntry::File(f) => f.objects().first().cloned(),
            _ => None,
        })
        .unwrap();
    let mut bad = BTreeMap::new();
    bad.insert(
        "packed.bin".to_owned(),
        CheckpointEntry::File(CheckpointFile {
            path: "packed.bin".to_owned(),
            executable: false,
            size: 2,
            content: CheckpointContent::Packed {
                bundle_object_id: object_id,
                offset: 0,
                length: 6,
            },
            tier: af_wire::durable_task::CheckpointTier::Required,
        }),
    );
    let failing = Guest::default();
    stream_into(&Resolved::from(bad), &store, &failing, u64::MAX)
        .await
        .unwrap_err();
    assert!(failing.held().nodes.is_empty());
}
