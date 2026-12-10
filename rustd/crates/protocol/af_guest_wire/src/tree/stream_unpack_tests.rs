//! Edge-case, validation, and cleanup coverage for [`super::StreamUnpacker`].

#![expect(
    clippy::unwrap_used,
    reason = "test module: panicking on unmet setup preconditions fails loudly"
)]

use std::borrow::Cow;
use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use cap_std::ambient_authority;
use cap_std::fs::Dir;

use super::StreamUnpacker;
use crate::protocol::ImportEntryKind;

fn temp_dir() -> (tempfile::TempDir, Dir) {
    let temp = tempfile::tempdir().unwrap();
    let dir = Dir::open_ambient_dir(temp.path(), ambient_authority()).unwrap();
    (temp, dir)
}

fn open(dir: &Dir, at: &str, clean_target: bool, closed: &Arc<AtomicBool>) -> StreamUnpacker {
    StreamUnpacker::open(
        dir.try_clone().unwrap(),
        PathBuf::from(at),
        clean_target,
        Arc::clone(closed),
    )
    .unwrap()
}

#[test]
fn stream_unpacker_refuses_invalid_entries_and_overruns_and_cleans_up() {
    let (_temp, dir) = temp_dir();
    let closed = Arc::new(AtomicBool::new(false));

    // Empty path directory is a no-op; empty path file/symlink/hardlink/source are refused.
    let mut u = open(&dir, ".", false, &closed);
    assert!(format!("{u:?}").contains("StreamUnpacker"));
    u.entry(".", 0o755, ImportEntryKind::Directory).unwrap();
    u.entry(".", 0o644, ImportEntryKind::File { size: 0 })
        .unwrap_err();

    let mut u = open(&dir, ".", false, &closed);
    u.entry(
        ".",
        0o777,
        ImportEntryKind::Symlink {
            target: Cow::Borrowed("a"),
        },
    )
    .unwrap_err();

    let mut u = open(&dir, ".", false, &closed);
    u.entry(
        ".",
        0o644,
        ImportEntryKind::Hardlink {
            source: Cow::Borrowed("a"),
        },
    )
    .unwrap_err();

    let mut u = open(&dir, ".", false, &closed);
    u.entry(
        "link",
        0o644,
        ImportEntryKind::Hardlink {
            source: Cow::Borrowed("."),
        },
    )
    .unwrap_err();

    // Chunk and hole without open regular file fail and clean up.
    let mut u = open(&dir, ".", false, &closed);
    u.chunk(b"orphan").unwrap_err();

    let mut u = open(&dir, ".", false, &closed);
    u.hole(16).unwrap_err();

    // Chunk and hole overruns fail and clean up; zero-byte slice in chunk seeks sparsely.
    let mut u = open(&dir, ".", false, &closed);
    u.entry("z", 0o644, ImportEntryKind::File { size: 4 })
        .unwrap();
    u.chunk(&[0_u8; 4]).unwrap();
    u.chunk(b"x").unwrap_err();

    let mut u = open(&dir, ".", false, &closed);
    u.entry("h", 0o644, ImportEntryKind::File { size: 4 })
        .unwrap();
    u.hole(8).unwrap_err();

    // Closed connection refuses commit on an open unpacker as well as fresh open().
    let u = open(&dir, ".", false, &closed);
    closed.store(true, Ordering::SeqCst);
    u.commit().unwrap_err();
    StreamUnpacker::open(
        dir.try_clone().unwrap(),
        PathBuf::from("."),
        false,
        Arc::clone(&closed),
    )
    .unwrap_err();
}

#[test]
fn stream_unpacker_cleanup_restores_readonly_dirs_and_handles_clean_vs_overlay() {
    let (temp, dir) = temp_dir();
    let closed = Arc::new(AtomicBool::new(false));

    // Overlay mode (`clean_target = false`): created dirs, deferred dirs, and files are removed on abort.
    let mut u = open(&dir, "sub/target", false, &closed);
    u.entry("./nested", 0o555, ImportEntryKind::Directory)
        .unwrap();
    u.entry("nested/file.txt", 0o644, ImportEntryKind::File { size: 5 })
        .unwrap();
    u.chunk(b"hello").unwrap();
    // Conflict when parent component is a regular file.
    u.entry(
        "nested/file.txt/child",
        0o644,
        ImportEntryKind::File { size: 1 },
    )
    .unwrap_err();
    assert!(!temp.path().join("sub/target/nested/file.txt").exists());
    assert!(!temp.path().join("sub/target").exists());

    // Clean target mode (`clean_target = true`) with newly created root removes root on abort/drop.
    let mut u = open(&dir, "clean-root", true, &closed);
    u.entry("ro", 0o500, ImportEntryKind::Directory).unwrap();
    u.entry("ro/a.txt", 0o644, ImportEntryKind::File { size: 2 })
        .unwrap();
    u.chunk(b"hi").unwrap();
    u.commit().unwrap();
    assert_eq!(
        std::fs::metadata(temp.path().join("clean-root/ro"))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o500
    );

    // Re-opening clean target wipes the read-only subdir cleanly, and abort removes created_root.
    let mut u = open(&dir, "clean-root", true, &closed);
    u.entry("short", 0o644, ImportEntryKind::File { size: 10 })
        .unwrap();
    u.commit().unwrap_err();
    assert!(!temp.path().join("clean-root/ro").exists());

    let mut fresh = open(&dir, "fresh-root", true, &closed);
    fresh
        .entry("a", 0o644, ImportEntryKind::File { size: 1 })
        .unwrap();
    fresh.abort();
    assert!(!temp.path().join("fresh-root").exists());

    // Direct helper edge checks (`stream_io.rs:98,120` & `stream_unpack.rs:302` multi-dir reverse sort).
    assert_eq!(
        super::stream_io::join_at(std::path::Path::new("sub"), std::path::Path::new("")),
        PathBuf::from("sub")
    );
    super::stream_io::wipe_contents(&dir, std::path::Path::new("does-not-exist")).unwrap();
    let mut nested = open(&dir, "multi-dir", false, &closed);
    nested
        .entry("a/b/c", 0o755, ImportEntryKind::Directory)
        .unwrap();
    nested.abort();
    assert!(!temp.path().join("multi-dir").exists());

    // Tar stream edge cases: PAX global header skip (`51`), chunk-limit flush (`119`), FIFO refusal (`80`).
    let tar_bytes = {
        let mut buf = Vec::new();
        let mut builder = tar::Builder::new(&mut buf);
        let mut pax = tar::Header::new_ustar();
        pax.set_entry_type(tar::EntryType::XGlobalHeader);
        pax.set_size(0);
        pax.set_cksum();
        builder
            .append_data(&mut pax, "pax_global_header", std::io::empty())
            .unwrap();

        let body = vec![b'X'; 128 * 1024];
        let mut file_hdr = tar::Header::new_gnu();
        file_hdr.set_entry_type(tar::EntryType::Regular);
        file_hdr.set_mode(0o644);
        file_hdr.set_size(u64::try_from(body.len()).unwrap());
        file_hdr.set_cksum();
        builder
            .append_data(&mut file_hdr, "big.bin", body.as_slice())
            .unwrap();
        builder.finish().unwrap();
        drop(builder);
        buf
    };
    let mut chunks = 0_usize;
    super::tar_stream::feed_tar_stream(tar_bytes.as_slice(), 100 * 1024, |item| {
        if matches!(item, super::tar_stream::TarStreamItem::Chunk(_)) {
            chunks += 1;
        }
        Ok(())
    })
    .unwrap();
    assert!(chunks >= 2);

    let fifo_tar = {
        let mut buf = Vec::new();
        let mut builder = tar::Builder::new(&mut buf);
        let mut hdr = tar::Header::new_gnu();
        hdr.set_entry_type(tar::EntryType::Fifo);
        hdr.set_mode(0o644);
        hdr.set_size(0);
        hdr.set_cksum();
        builder
            .append_data(&mut hdr, "pipe", std::io::empty())
            .unwrap();
        builder.finish().unwrap();
        drop(builder);
        buf
    };
    super::tar_stream::feed_tar_stream(fifo_tar.as_slice(), 4096, |_| Ok(())).unwrap_err();
}
