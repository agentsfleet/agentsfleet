//! Streaming export and direct streaming import behavior when the connection
//! closes mid-transfer or rejects out-of-workspace paths.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::error::Error as _;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::Arc;

use super::super::tests::fixture;
use super::Chunks;
use af_guest_wire::protocol::ImportEntryKind;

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

    let (open_rx, open_handle) = workspace.export(&["."], CHUNK_BYTES).unwrap();
    let open = open_rx.recv();
    workspace.close();
    drop(open_rx);
    open_handle.join().unwrap();
    let (closed_rx, closed_handle) = workspace.export(&["."], CHUNK_BYTES).unwrap();
    let closed = closed_rx.recv();
    drop(closed_rx);
    closed_handle.join().unwrap();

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

    let mut open = workspace
        .open_import_stream(Path::new("open"), false)
        .unwrap();
    open.entry("kept.txt", 0o644, ImportEntryKind::File { size: 4 })
        .unwrap();
    open.chunk(b"kept").unwrap();
    let landed = open.commit().unwrap();

    workspace.close();
    let refused = workspace
        .open_import_stream(Path::new("closed"), false)
        .err()
        .unwrap();

    let root = scratch.path().join("workspace");
    assert_eq!(landed.entries, 1);
    assert_eq!(fs::read(root.join("open/kept.txt")).unwrap(), b"kept");
    assert_eq!(kind(&refused), Some(io::ErrorKind::ConnectionAborted));
    assert!(!root.join("closed").exists(), "nothing was written");
}

/// A path that leaves the workspace is refused before anything is packed.
#[test]
fn an_export_of_a_path_outside_the_workspace_is_refused_before_anything_is_packed() {
    let (_scratch, workspace) = fixture();

    let refused = workspace.export(&["../escape"], CHUNK_BYTES).unwrap_err();

    assert!(refused.is_path_refused(), "{refused:?}");
}

/// An export reaches its reader in chunks of at most the size asked, one
/// after another, until the pack ends: a stream whose length is a whole
/// number of chunks ends with no empty one.
#[test]
fn an_export_arrives_in_chunks_of_the_size_asked_and_ends_with_the_pack() {
    let (scratch, workspace) = fixture();
    fs::write(scratch.path().join("workspace/big.txt"), vec![b'x'; 2048]).unwrap();

    let (rx, handle) = workspace.export(&["."], 512).unwrap();
    let chunks: Vec<_> = rx.into_iter().collect();
    handle.join().unwrap();

    let sizes: Vec<_> = chunks
        .iter()
        .map(|chunk| chunk.as_ref().unwrap().len())
        .collect();
    // The header, the four blocks of the file, and the two that end a tar.
    assert_eq!(sizes, [512; 7]);
}

/// A pack whose reader has gone stops at the first chunk it cannot hand
/// over, with a broken pipe: nothing is owed to a reader that is not there.
#[test]
fn a_chunk_writer_whose_reader_is_gone_stops_at_the_chunk_it_cannot_hand_over() {
    let (sender, receiver) = std::sync::mpsc::sync_channel(1);
    drop(receiver);
    let mut writer = Chunks {
        sender,
        chunk_bytes: 4,
        buffer: Vec::new(),
        closed: Arc::default(),
    };

    let held_back = io::Write::write(&mut writer, b"ab").unwrap();
    let refused = io::Write::write(&mut writer, b"cd").unwrap_err();

    assert_eq!(
        held_back, 2,
        "a chunk not yet full is held, not handed over"
    );
    assert_eq!(refused.kind(), io::ErrorKind::BrokenPipe);
}
