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

/// A file past one chunk is handed on as two, after its entry; a directory,
/// a link and a second name are entries, the second name read again from the
/// first; a pipe is nothing; and a reader that stops is not read further.
#[tokio::test]
async fn test_a_quiesce_reads_as_entries_with_each_files_chunks_after_it() {
    let big = vec![1; usize::try_from(CHECKPOINT_OBJECT_BYTES).unwrap() + 1];
    let spool = spooled(&stream(&[
        ("./dir/", EntryType::Directory, b""),
        ("dir/big", EntryType::Regular, &big),
        ("dir/link", EntryType::Symlink, b"big"),
        ("dir/same", EntryType::Link, b"dir/big"),
        ("pipe", EntryType::Fifo, b""),
    ]));

    let streamed: Vec<Change> = changes(spool.path().to_owned(), u64::MAX)
        .map(Result::unwrap)
        .collect()
        .await;
    let stopped = read_all(spool.path(), Some(2)).unwrap();
    let stopped_in_a_chunk = read_all(spool.path(), Some(3)).unwrap();
    let stopped_in_a_second_name = read_all(spool.path(), Some(5)).unwrap();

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
    assert_eq!(stopped_in_a_second_name.len(), 5);
}

/// A name leaving the workspace, a second name of nothing packed and a file
/// shorter than its size each end the read with a failure; a dropped reader
/// ends it with none.
#[tokio::test]
async fn test_a_quiesce_no_walk_packs_is_refused() {
    for refused in [
        stream(&[("/etc/passwd", EntryType::Regular, b"x")]),
        stream(&[("../out", EntryType::Regular, b"x")]),
        stream(&[("dir/same", EntryType::Link, b"missing")]),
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

/// A second name counts its first's bytes against the room, as the file of
/// its own it is saved as; one naming a file packed only after it, or no
/// file, is refused.
#[test]
fn a_second_name_counts_against_the_room_and_names_an_earlier_file() {
    let linked = spooled(&stream(&[
        ("a", EntryType::Regular, &[1; 9]),
        ("b", EntryType::Link, b"a"),
    ]));
    let early = spooled(&stream(&[
        ("b", EntryType::Link, b"a"),
        ("a", EntryType::Regular, &[1; 9]),
    ]));

    let refused = read(linked.path(), 17, &mut |_change| true).unwrap_err();
    let fits = read(linked.path(), 18, &mut |_change| true);
    let before = read(early.path(), u64::MAX, &mut |_change| true).unwrap_err();

    assert_eq!(
        cause(&refused).map(io::Error::kind),
        Some(io::ErrorKind::FileTooLarge)
    );
    assert!(fits.is_ok(), "{fits:?}");
    assert_eq!(
        cause(&before).map(ToString::to_string).as_deref(),
        Some("a second name links to no file packed before it")
    );
}

/// The input and output failure a read ended with.
fn cause(failure: &crate::Error) -> Option<&io::Error> {
    std::error::Error::source(failure)?.downcast_ref::<io::Error>()
}

/// The bytes this thread has read so far, as the kernel counts them.
#[cfg(target_os = "linux")]
fn read_by_this_thread() -> u64 {
    let io = std::fs::read_to_string("/proc/thread-self/io").unwrap();
    io.lines()
        .find_map(|line| line.strip_prefix("rchar: "))
        .unwrap()
        .parse()
        .unwrap()
}

/// A thousand second names of a file packed after a thousand directories
/// read the spool about twice: each name reads the file again from its own
/// header, never the stream again from its start, which would read it
/// hundreds of times.
#[cfg(target_os = "linux")]
#[test]
fn a_thousand_hard_links_to_one_file_save_in_linear_time() {
    let names: Vec<String> = (0..1000).map(|n| format!("n{n}")).collect();
    let mut entries: Vec<(&str, EntryType, &[u8])> = names
        .iter()
        .map(|name| (name.as_str(), EntryType::Directory, &b""[..]))
        .collect();
    entries.push(("target", EntryType::Regular, b"x"));
    let links: Vec<String> = (0..1000).map(|n| format!("l{n}")).collect();
    entries.extend(
        links
            .iter()
            .map(|link| (link.as_str(), EntryType::Link, &b"target"[..])),
    );
    let bytes = stream(&entries);
    let spool = spooled(&bytes);
    let mut files = 0;

    let before = read_by_this_thread();
    read(spool.path(), u64::MAX, &mut |change| {
        files += usize::from(matches!(change, Change::Entry(CheckpointEntry::File(_))));
        true
    })
    .unwrap();
    let read_bytes = read_by_this_thread() - before;

    assert_eq!(files, 1001);
    let spool_bytes = u64::try_from(bytes.len()).unwrap();
    assert!(
        read_bytes <= 4 * spool_bytes,
        "{read_bytes} bytes read for a {spool_bytes}-byte spool"
    );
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

/// A sparse file and a second name of it save as two files of its whole
/// size, and both restore as such, their one block of data at the end.
#[tokio::test]
async fn a_sparse_file_with_a_hard_link_saves_and_restores() {
    let mut builder = Builder::new(Vec::new());
    let (header, data) = sparse("a");
    builder.append(&header, data.as_slice()).unwrap();
    let mut link = Header::new_gnu();
    link.set_entry_type(EntryType::Link);
    link.set_size(0);
    builder.append_link(&mut link, "b", "a").unwrap();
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
    let spools = tempfile::tempdir().unwrap();
    let packed = stream::pack(&tree, &store, spools.path(), 2 << 20)
        .await
        .unwrap();

    assert_eq!(
        sizes,
        [("a".to_owned(), 1 << 20), ("b".to_owned(), 1 << 20)]
    );
    let mut restored = Vec::new();
    for entry in tar::Archive::new(packed).entries().unwrap() {
        let mut entry = entry.unwrap();
        let path = entry.path().unwrap().to_string_lossy().into_owned();
        let mut content = Vec::new();
        io::Read::read_to_end(&mut entry, &mut content).unwrap();
        let tail = content.split_off(content.len() - 512);
        let holes = content.iter().all(|byte| *byte == 0);
        restored.push((path, content.len() + 512, holes, tail == data));
    }
    assert_eq!(
        restored,
        [
            ("a".to_owned(), 1 << 20, true, true),
            ("b".to_owned(), 1 << 20, true, true)
        ]
    );
}
