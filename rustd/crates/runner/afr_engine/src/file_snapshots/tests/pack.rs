#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::io::{self, Write as _};
use std::path::Path;

use af_chunk_store::{Change, ChunkSource as _, ChunkStore as _, MemoryStore};
use af_wire::durable_task::{CHECKPOINT_OBJECT_BYTES, CheckpointEntry};
use futures_util::StreamExt as _;
use tar::{Builder, EntryType, Header};

use super::{changes, named, read, relative};
use crate::engine::fresh_sandbox_id;
use crate::file_snapshots::stream;
use crate::file_snapshots::tests::guest::{Guest, Node};

/// A tar stream of `entries`, each `(name, type, content)`, its names
/// written raw so a test can name one no builder would.
fn stream(entries: &[(&str, EntryType, &[u8])]) -> Vec<u8> {
    let mut builder = Builder::new(Vec::new());
    for (name, kind, content) in entries {
        let mut header = Header::new_gnu();
        let raw = header.as_old_mut().name.iter_mut();
        raw.zip(name.bytes()).for_each(|(slot, byte)| *slot = byte);
        header.set_entry_type(*kind);
        header.set_mode(0o755);
        header.set_size(u64::try_from(content.len()).unwrap());
        if *kind == EntryType::Link || *kind == EntryType::Symlink {
            header.set_size(0);
            header
                .set_link_name(std::str::from_utf8(content).unwrap())
                .unwrap();
        }
        header.set_cksum();
        let data: &[u8] = if header.size().unwrap() == 0 {
            &[]
        } else {
            content
        };
        builder.append(&header, data).unwrap();
    }
    builder.into_inner().unwrap()
}

/// `bytes` written to a fresh file; the file and where it is.
fn spooled(bytes: &[u8]) -> tempfile::NamedTempFile {
    let mut spool = tempfile::NamedTempFile::new().unwrap();
    spool.write_all(bytes).unwrap();
    spool
}

/// What reading `spool` hands on, until `stop_after` changes when given.
fn read_all(spool: &Path, stop_after: Option<usize>) -> crate::Result<Vec<Change>> {
    let mut seen = Vec::new();
    read(spool, u64::MAX, &mut |change| {
        seen.push(change);
        stop_after.is_none_or(|stop| seen.len() < stop)
    })?;
    Ok(seen)
}

fn entry(change: &Change) -> Option<&CheckpointEntry> {
    match change {
        Change::Entry(entry) => Some(entry),
        Change::Chunk { .. } => None,
    }
}

/// A file past one chunk is handed on as two, after its entry, and so is a
/// second name of it, packed as the file it is saved as; a directory and a
/// link are entries; a pipe is nothing; and a reader that stops is not read
/// further.
#[tokio::test]
async fn test_a_quiesce_reads_as_entries_with_each_files_chunks_after_it() {
    let big = vec![1; usize::try_from(CHECKPOINT_OBJECT_BYTES).unwrap() + 1];
    let spool = spooled(&stream(&[
        ("./dir/", EntryType::Directory, b""),
        ("dir/big", EntryType::Regular, &big),
        ("dir/link", EntryType::Symlink, b"big"),
        ("dir/same", EntryType::Regular, &big),
        ("pipe", EntryType::Fifo, b""),
    ]));

    let streamed: Vec<Change> = changes(spool.path().to_owned(), u64::MAX)
        .map(Result::unwrap)
        .collect()
        .await;
    let stopped = read_all(spool.path(), Some(2)).unwrap();
    let stopped_in_a_chunk = read_all(spool.path(), Some(3)).unwrap();
    let stopped_in_the_second_name = read_all(spool.path(), Some(5)).unwrap();

    let entries: Vec<&CheckpointEntry> = streamed.iter().filter_map(entry).collect();
    let paths: Vec<&str> = entries.iter().map(|entry| entry.path()).collect();
    assert_eq!(paths, ["dir", "dir/big", "dir/link", "dir/same"]);
    assert_eq!(
        streamed.len(),
        8,
        "four entries and two files of two chunks"
    );
    let Some(CheckpointEntry::File(same)) = entries.get(3) else {
        unreachable!("a second name is a file")
    };
    assert!(same.executable && same.size == u64::try_from(big.len()).unwrap());
    assert_eq!(stopped.len(), 2);
    assert_eq!(stopped_in_a_chunk.len(), 3);
    assert_eq!(stopped_in_the_second_name.len(), 5);
}

/// A name leaving the workspace and a file shorter than its size each end
/// the read with a failure; a dropped reader ends it with none.
#[tokio::test]
async fn test_a_quiesce_no_walk_packs_is_refused() {
    for refused in [
        stream(&[("/etc/passwd", EntryType::Regular, b"x")]),
        stream(&[("../out", EntryType::Regular, b"x")]),
    ] {
        read_all(spooled(&refused).path(), None).unwrap_err();
    }
    let mut short = stream(&[("cut", EntryType::Regular, &[3; 600])]);
    short.truncate(512 + 100);
    let cut = spooled(&short);
    let cut_read = changes(cut.path().to_owned(), u64::MAX)
        .collect::<Vec<_>>()
        .await;
    assert!(cut_read.last().unwrap().is_err());
    let claimed = spooled(&stream(&[("big", EntryType::Regular, &[1; 9])]));
    read(claimed.path(), 8, &mut |_change| true).unwrap_err();
    relative(Path::new(".")).unwrap_err();
    named(None).unwrap_err();
}

/// Every name of a file is packed with its bytes, and counts them against
/// the room, as the file of its own it is saved as.
#[test]
fn every_name_of_a_file_counts_its_bytes_against_the_room() {
    let named_twice = spooled(&stream(&[
        ("a", EntryType::Regular, &[1; 9]),
        ("b", EntryType::Regular, &[1; 9]),
    ]));

    let refused = read(named_twice.path(), 17, &mut |_change| true).unwrap_err();
    let fits = read(named_twice.path(), 18, &mut |_change| true);

    assert_eq!(
        cause(&refused).map(io::Error::kind),
        Some(io::ErrorKind::FileTooLarge)
    );
    assert!(fits.is_ok(), "{fits:?}");
}

/// A second name packed as a link is refused, wherever the file it names
/// sits, and is handed on as nothing: a quiesce packs every name as a file,
/// and a reader that followed a link would keep every file its stream named.
#[test]
fn a_second_name_packed_as_a_link_is_refused() {
    let linked: [(&str, EntryType, &[u8]); 2] = [
        ("a", EntryType::Regular, &[1; 9]),
        ("b", EntryType::Link, b"a"),
    ];
    let early = [linked[1], linked[0]];
    for entries in [linked, early] {
        let spool = spooled(&stream(&entries));
        let mut paths = Vec::new();

        let refused = read(spool.path(), u64::MAX, &mut |change| {
            paths.extend(entry(&change).map(|entry| entry.path().to_owned()));
            true
        })
        .unwrap_err();

        assert_eq!(
            cause(&refused).map(io::Error::kind),
            Some(io::ErrorKind::InvalidData)
        );
        assert_eq!(
            cause(&refused).map(ToString::to_string).as_deref(),
            Some("a second name packed as a link, which a quiesce never packs")
        );
        assert!(!paths.contains(&"b".to_owned()), "{paths:?}");
    }
}

/// The input and output failure a read ended with.
fn cause(failure: &crate::Error) -> Option<&io::Error> {
    std::error::Error::source(failure)?.downcast_ref::<io::Error>()
}

/// A sparse file of one mebibyte, its one block of data at its end, as GNU
/// tar packs one: its header names the block, and only the block follows.
fn sparse(name: &str) -> (Header, Vec<u8>) {
    let real = 1 << 20;
    let data = vec![7; 512];
    let mut header = Header::new_gnu();
    header.set_path(name).unwrap();
    header.set_entry_type(EntryType::GNUSparse);
    header.set_mode(0o644);
    header.set_size(512);
    let gnu = header.as_gnu_mut().unwrap();
    gnu.set_real_size(real);
    gnu.sparse[0].set_offset(real - 512);
    gnu.sparse[0].set_length(512);
    header.set_cksum();
    (header, data)
}

/// A sparse file packed under each of its two names saves as two files of
/// its whole size, and both restore as such, their one block of data at the
/// end.
#[tokio::test]
async fn a_sparse_file_packed_under_two_names_saves_and_restores_as_two_files() {
    let mut builder = Builder::new(Vec::new());
    let (first, data) = sparse("a");
    let (second, _same) = sparse("b");
    builder.append(&first, data.as_slice()).unwrap();
    builder.append(&second, data.as_slice()).unwrap();
    let spool = spooled(&builder.into_inner().unwrap());
    let store = MemoryStore::default();
    let id = fresh_sandbox_id();
    let mut publication = store.publish(&id, None).await.unwrap();

    let seen = read_all(spool.path(), None).unwrap();
    let sizes: Vec<(String, u64)> = seen
        .iter()
        .filter_map(entry)
        .filter_map(|entry| match entry {
            CheckpointEntry::File(file) => Some((file.path.clone(), file.size)),
            _other => None,
        })
        .collect();
    for change in seen {
        publication.add(change).await.unwrap();
    }
    publication.commit().await.unwrap();
    let tree = store.tree(&id).await.unwrap().tree;
    let guest = Guest::default();
    stream::stream_into(&tree, &store, &guest, 2 << 20)
        .await
        .unwrap();

    assert_eq!(
        sizes,
        [("a".to_owned(), 1 << 20), ("b".to_owned(), 1 << 20)]
    );
    let held = guest.held();
    let mut restored = Vec::new();
    for (path, node) in &held.nodes {
        let Node::File { bytes, .. } = node else {
            assert_eq!(path, "<unexpected non-file>");
            continue;
        };
        let mut content = bytes.clone();
        let tail = content.split_off(content.len() - 512);
        let holes = content.iter().all(|byte| *byte == 0);
        restored.push((path.clone(), content.len() + 512, holes, tail == data));
    }
    assert_eq!(
        restored,
        [
            ("a".to_owned(), 1 << 20, true, true),
            ("b".to_owned(), 1 << 20, true, true)
        ]
    );
}
