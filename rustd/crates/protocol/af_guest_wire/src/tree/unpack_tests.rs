//! A stream is checked whole and then lands under the directory handle alone:
//! what it names beside what is there, and what it may not carry.
#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs;
use std::io::Cursor;
use std::os::unix::fs::symlink;
use std::path::Path;

use cap_std::ambient_authority;
use cap_std::fs::Dir;
use jsonrpsee_types::error::INVALID_PARAMS_CODE;
use tar::{Builder, EntryType, Header};

use super::unpack;
use crate::Imported;

/// A scratch directory the unpack lands in, one below another the stream
/// must never reach, and a handle on the inner one.
fn workspace() -> (tempfile::TempDir, Dir) {
    let scratch = tempfile::tempdir().unwrap();
    fs::create_dir(scratch.path().join("inside")).unwrap();
    let dir = Dir::open_ambient_dir(scratch.path().join("inside"), ambient_authority()).unwrap();
    (scratch, dir)
}

/// The stream `build` writes, as the spool an unpack reads twice.
fn stream(build: impl FnOnce(&mut Builder<Vec<u8>>)) -> Cursor<Vec<u8>> {
    let mut builder = Builder::new(Vec::new());
    build(&mut builder);
    Cursor::new(builder.into_inner().unwrap())
}

/// A header of `kind` that carries `size` bytes.
fn header(kind: EntryType, size: usize) -> Header {
    let mut header = Header::new_gnu();
    header.set_entry_type(kind);
    header.set_mode(if kind == EntryType::Directory {
        0o755
    } else {
        0o644
    });
    header.set_size(u64::try_from(size).unwrap());
    header
}

/// Appends the regular file `path` holding `content`.
fn file(builder: &mut Builder<Vec<u8>>, path: &str, content: &[u8]) {
    let mut header = header(EntryType::Regular, content.len());
    builder.append_data(&mut header, path, content).unwrap();
}

/// Appends an entry whose name is written as given, with a leading `./` the
/// builder would otherwise drop, as `tar -C dir .` writes every name.
fn named_raw(builder: &mut Builder<Vec<u8>>, name: &str, kind: EntryType, link: &str, body: &[u8]) {
    let mut header = header(kind, body.len());
    let old = header.as_old_mut();
    for (slot, byte) in old.name.iter_mut().zip(name.bytes()) {
        *slot = byte;
    }
    for (slot, byte) in old.linkname.iter_mut().zip(link.bytes()) {
        *slot = byte;
    }
    header.set_cksum();
    builder.append(&header, body).unwrap();
}

/// A git archive leads with a global header carrying the commit; it names no
/// file, so it lands nothing and counts for nothing, and the entries after it
/// land.
#[test]
fn a_stream_led_by_a_global_header_lands_the_entries_after_it_and_counts_only_them() {
    let (_scratch, dir) = workspace();
    let comment = b"52 comment=0123456789abcdef0123456789abcdef01234567\n";
    let spool = stream(|builder| {
        let mut global = header(EntryType::XGlobalHeader, comment.len());
        builder
            .append_data(&mut global, "pax_global_header", &comment[..])
            .unwrap();
        file(builder, "README.md", b"hello");
    });

    let imported = unpack(&dir, Path::new(""), spool).unwrap();

    assert_eq!(
        imported,
        Imported {
            entries: 1,
            bytes: 5
        }
    );
    assert_eq!(dir.read_to_string("README.md").unwrap(), "hello");
    assert_eq!(
        dir.symlink_metadata("pax_global_header")
            .unwrap_err()
            .kind(),
        std::io::ErrorKind::NotFound
    );
}

/// `tar -C dir .` names every entry under `./`, the root as `./` itself, and
/// a link may name its target the same way: all land where the plain names do.
#[test]
fn names_and_link_targets_led_by_the_current_directory_land_where_plain_ones_do() {
    let (_scratch, dir) = workspace();
    let spool = stream(|builder| {
        named_raw(builder, "./", EntryType::Directory, "", b"");
        named_raw(builder, "./notes/", EntryType::Directory, "", b"");
        named_raw(builder, "./notes/a.txt", EntryType::Regular, "", b"words");
        named_raw(
            builder,
            "./latest",
            EntryType::Symlink,
            "./notes/a.txt",
            b"",
        );
    });

    let imported = unpack(&dir, Path::new(""), spool).unwrap();

    assert_eq!(
        imported,
        Imported {
            entries: 3,
            bytes: 5
        }
    );
    assert_eq!(dir.read_to_string("notes/a.txt").unwrap(), "words");
    assert_eq!(
        dir.read_link_contents("latest").unwrap(),
        Path::new("./notes/a.txt")
    );
}

/// What a stream names replaces what is there: a file under a name that held
/// a file is written anew, and one under a name that held a link replaces the
/// link, so nothing is written through it to what it pointed at.
#[test]
fn an_entry_replaces_the_file_or_link_at_its_name_and_never_writes_through_it() {
    let (scratch, dir) = workspace();
    fs::write(scratch.path().join("inside/old.txt"), "an older file").unwrap();
    fs::write(
        scratch.path().join("outside.txt"),
        "not the stream's to change",
    )
    .unwrap();
    symlink("../outside.txt", scratch.path().join("inside/link.txt")).unwrap();
    let spool = stream(|builder| {
        file(builder, "old.txt", b"new");
        file(builder, "link.txt", b"inside");
    });

    unpack(&dir, Path::new(""), spool).unwrap();

    assert_eq!(dir.read_to_string("old.txt").unwrap(), "new");
    assert_eq!(dir.read_to_string("link.txt").unwrap(), "inside");
    assert!(!dir.symlink_metadata("link.txt").unwrap().is_symlink());
    assert_eq!(
        fs::read_to_string(scratch.path().join("outside.txt")).unwrap(),
        "not the stream's to change"
    );
}

/// A file cannot land over a directory: the unpack stops, saying which kind
/// of failure it was, and leaves the directory as it was.
#[test]
fn a_file_entry_over_a_directory_is_refused_and_the_directory_stays() {
    let (scratch, dir) = workspace();
    fs::create_dir(scratch.path().join("inside/taken")).unwrap();
    fs::write(scratch.path().join("inside/taken/kept.txt"), "kept").unwrap();
    let spool = stream(|builder| file(builder, "taken", b"a file"));

    let refused = unpack(&dir, Path::new(""), spool).unwrap_err();

    assert_eq!(refused.rpc_code(), INVALID_PARAMS_CODE, "{refused}");
    assert_eq!(dir.read_to_string("taken/kept.txt").unwrap(), "kept");
}

/// A name the file system cannot hold fails the unpack with the caller's
/// code, not the guest agent's, and lands no file by that name.
#[test]
fn a_name_longer_than_a_file_name_may_be_is_refused_as_the_callers_mistake() {
    let (scratch, dir) = workspace();
    let long = "n".repeat(300);
    let spool = stream(|builder| file(builder, &long, b"never lands"));

    let refused = unpack(&dir, Path::new(""), spool).unwrap_err();

    assert_eq!(refused.rpc_code(), INVALID_PARAMS_CODE, "{refused}");
    assert_eq!(
        fs::read_dir(scratch.path().join("inside")).unwrap().count(),
        0
    );
}

/// A pipe among the entries refuses the whole stream before the file ahead of
/// it is written.
#[test]
fn a_pipe_entry_refuses_the_whole_stream_before_anything_lands() {
    let (scratch, dir) = workspace();
    let spool = stream(|builder| {
        file(builder, "ahead.txt", b"written only if the stream passes");
        let mut pipe = header(EntryType::Fifo, 0);
        builder.append_data(&mut pipe, "pipe", &b""[..]).unwrap();
    });

    let refused = unpack(&dir, Path::new(""), spool).unwrap_err();

    let expected = crate::error::not_a_file();
    assert_eq!(refused.rpc_code(), expected.rpc_code());
    assert_eq!(refused.wire_message(), expected.wire_message());
    assert_eq!(
        fs::read_dir(scratch.path().join("inside")).unwrap().count(),
        0
    );
}

/// A symlink entry cannot act as a directory ancestor for a later archive entry.
#[test]
fn a_chained_symlink_ancestor_escape_is_refused_before_anything_lands() {
    let (scratch, dir) = workspace();
    let spool = stream(|builder| {
        named_raw(builder, "a/b/c", EntryType::Symlink, "../..", b"");
        file(builder, "a/b/c/evil.txt", b"escaped");
    });

    let refused = unpack(&dir, Path::new(""), spool).unwrap_err();

    assert_eq!(refused.rpc_code(), crate::protocol::PATH_REFUSED_CODE);
    assert_eq!(
        fs::read_dir(scratch.path().join("inside")).unwrap().count(),
        0
    );
    assert!(!scratch.path().join("evil.txt").exists());
}
