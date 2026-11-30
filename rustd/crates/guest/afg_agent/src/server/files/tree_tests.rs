//! A pack and an unpack whose connection has ended: each stops at the next
//! entry it would write or read.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::error::Error as _;
use std::fs;
use std::io;
use std::path::Path;

use cap_std::ambient_authority;
use cap_std::fs::Dir;

use super::super::tests::fixture;
use af_guest_wire::tree::{SecondNames, pack};

/// The most one chunk of an export holds here.
const CHUNK_BYTES: usize = 64 * 1024;

/// Why `refused` stopped, as the operating system's kind of it.
fn kind(refused: &af_guest_wire::Error) -> Option<io::ErrorKind> {
    refused
        .source()
        .and_then(|cause| cause.downcast_ref::<io::Error>())
        .map(io::Error::kind)
}

#[test]
fn an_export_whose_connection_ended_stops_at_the_first_entry_it_would_write() {
    let (scratch, workspace) = fixture();
    fs::write(scratch.path().join("workspace/kept.txt"), b"kept").unwrap();

    let open = workspace.export(&["."], CHUNK_BYTES).unwrap().recv();
    workspace.close();
    let closed = workspace.export(&["."], CHUNK_BYTES).unwrap().recv();

    assert!(
        open.unwrap().is_ok_and(|chunk| !chunk.is_empty()),
        "an open connection's export packs its file"
    );
    let refused = closed.unwrap().unwrap_err();
    assert_eq!(kind(&refused), Some(io::ErrorKind::ConnectionAborted));
}

#[test]
fn an_import_whose_connection_ended_stops_before_it_writes_an_entry() {
    let (scratch, workspace) = fixture();
    let source = tempfile::tempdir().unwrap();
    fs::write(source.path().join("kept.txt"), b"kept").unwrap();
    let spool = workspace.spool().unwrap();
    let from = Dir::open_ambient_dir(source.path(), ambient_authority()).unwrap();
    pack(&from, &[Path::new(".")], SecondNames::Linked, &spool).unwrap();

    let landed = workspace.import(Path::new("open"), &spool).unwrap();
    workspace.close();
    let refused = workspace.import(Path::new("closed"), &spool).unwrap_err();

    let root = scratch.path().join("workspace");
    assert_eq!(landed.entries, 1);
    assert_eq!(fs::read(root.join("open/kept.txt")).unwrap(), b"kept");
    assert_eq!(kind(&refused), Some(io::ErrorKind::ConnectionAborted));
    assert!(!root.join("closed").exists(), "nothing was written");
}
