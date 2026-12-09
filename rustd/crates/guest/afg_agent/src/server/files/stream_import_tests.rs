//! Direct streaming unpack tests: zero temporary archive on `/workspace`,
//! sparse holes, read-only directory modes, set-id stripping, traversal and
//! symlink refusals, sealed-bundle bit-flip tampering, and mid-stream abort
//! cleanup.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::borrow::Cow;
use std::fs;
use std::os::unix::fs::{FileExt as _, PermissionsExt as _};
use std::path::Path;

use af_core::id::Uuid7;
use af_guest_wire::protocol::ImportEntryKind;
use af_wire::durable_task::{
    CheckpointCipher, CheckpointObject, CheckpointObjectStatus, CheckpointPlaintext,
};
use base64::Engine as _;
use zeroize::Zeroizing;

use super::Workspace;
use super::tests::fixture;

/// Logical size of the sparse file verified during direct streaming unpack.
const SPARSE_LEN: u64 = 16 * 1024 * 1024;
/// Offset of the non-zero island inside the sparse file.
const ISLAND_AT: u64 = SPARSE_LEN / 2;

fn dir_names(path: &Path) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

fn sealed_bundle(workspace: &Uuid7, payload: &[u8]) -> (CheckpointObject, Vec<u8>) {
    let key = base64::prelude::BASE64_STANDARD.encode([0x42_u8; 32]);
    let nonce = base64::prelude::BASE64_STANDARD.encode([0x24_u8; 12]);
    let object_id = Uuid7::parse("0195b4ba-8d3a-7000-8abc-000000000001").unwrap();
    let mut object = CheckpointObject {
        object_id: object_id.to_string(),
        repository: "owner/repo".to_owned(),
        status: CheckpointObjectStatus::Missing,
        cipher: CheckpointCipher::Aes256Gcm,
        plaintext: CheckpointPlaintext {
            sha256: af_core::etag::sha256_hex(payload),
            size: u64::try_from(payload.len()).unwrap(),
            kind: "bundle".to_owned(),
        },
        ciphertext_sha256: None,
        ciphertext_length: None,
        data_key: Some(key.clone()),
        nonce: Some(nonce.clone()),
        transfer: None,
    };
    let ciphertext =
        af_chunk_store::seal(workspace, &mut object, Zeroizing::new(payload.to_vec())).unwrap();
    object.ciphertext_sha256 = Some(af_core::etag::sha256_hex(&ciphertext));
    object.ciphertext_length = Some(u64::try_from(ciphertext.len()).unwrap());
    object.data_key = Some(key);
    object.nonce = Some(nonce);
    (object, ciphertext)
}

fn assert_zero_spool_sparse_and_modes(workspace: &Workspace, root: &Path) {
    let mut stream = workspace.open_import_stream(Path::new("."), true).unwrap();
    stream
        .entry("ro", 0o555, ImportEntryKind::Directory)
        .unwrap();
    stream
        .entry("ro/nested", 0o555, ImportEntryKind::Directory)
        .unwrap();
    stream
        .entry(
            "ro/nested/script.sh",
            0o4755,
            ImportEntryKind::File { size: 9 },
        )
        .unwrap();
    stream.chunk(b"#!/bin/sh").unwrap();
    // While streaming is still open, only the real target directories/files exist.
    assert_eq!(dir_names(root), ["ro"]);

    stream
        .entry(
            "sparse.bin",
            0o644,
            ImportEntryKind::File { size: SPARSE_LEN },
        )
        .unwrap();
    stream.hole(ISLAND_AT).unwrap();
    stream.chunk(b"island").unwrap();
    stream.hole(SPARSE_LEN - ISLAND_AT - 6).unwrap();

    let imported = stream.commit().unwrap();
    assert_eq!(imported.entries, 4);
    assert_eq!(imported.bytes, 9 + SPARSE_LEN);
    assert_eq!(dir_names(root), ["ro", "sparse.bin"]);

    let script_mode = fs::metadata(root.join("ro/nested/script.sh"))
        .unwrap()
        .permissions()
        .mode()
        & 0o7777;
    assert_eq!(script_mode, 0o755, "set-id bits are stripped");
    let ro_mode = fs::metadata(root.join("ro")).unwrap().permissions().mode() & 0o777;
    let nested_mode = fs::metadata(root.join("ro/nested"))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!((ro_mode, nested_mode), (0o555, 0o555));

    let sparse_meta = fs::metadata(root.join("sparse.bin")).unwrap();
    assert_eq!(sparse_meta.len(), SPARSE_LEN);
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::MetadataExt as _;
        assert!(
            sparse_meta.blocks() * 512 < 1_048_576,
            "sparse holes must stay unallocated, got {} blocks",
            sparse_meta.blocks()
        );
    }
    let sparse_file = fs::File::open(root.join("sparse.bin")).unwrap();
    let mut probe = [0_u8; 8];
    sparse_file
        .read_exact_at(&mut probe, ISLAND_AT - 1)
        .unwrap();
    assert_eq!(&probe, b"\0island\0");
}

fn assert_hostile_paths_refused_and_cleaned(workspace: &Workspace, root: &Path) {
    let attacks: [(&str, ImportEntryKind<'static>); 4] = [
        ("../escape", ImportEntryKind::File { size: 3 }),
        ("/etc/passwd", ImportEntryKind::File { size: 3 }),
        (
            "abs_link",
            ImportEntryKind::Symlink {
                target: Cow::Borrowed("/etc/passwd"),
            },
        ),
        (
            "sub/escape_link",
            ImportEntryKind::Symlink {
                target: Cow::Borrowed("../../outside"),
            },
        ),
    ];
    for (bad_path, bad_kind) in attacks {
        let mut attack = workspace.open_import_stream(Path::new("."), true).unwrap();
        attack
            .entry("innocent.txt", 0o644, ImportEntryKind::File { size: 2 })
            .unwrap();
        attack.chunk(b"ok").unwrap();
        let refused = attack.entry(bad_path, 0o644, bad_kind).unwrap_err();
        assert!(refused.is_path_refused(), "{bad_path}: {refused:?}");
        assert_eq!(
            dir_names(root),
            Vec::<String>::new(),
            "attack {bad_path} must leave zero leaked files"
        );
    }
}

fn assert_tampered_and_aborted_clean(workspace: &Workspace, root: &Path) {
    let ws_id = Uuid7::parse("0195b4ba-8d3a-7000-8abc-000000000002").unwrap();
    let (mut object, mut ciphertext) = sealed_bundle(&ws_id, b"authentic-bundle-bytes");
    if let Some(first) = ciphertext.first_mut() {
        *first ^= 0x01;
    }
    let mut tampered = workspace.open_import_stream(Path::new("."), true).unwrap();
    tampered
        .entry("first.txt", 0o644, ImportEntryKind::File { size: 5 })
        .unwrap();
    tampered.chunk(b"hello").unwrap();
    af_chunk_store::open(&ws_id, &mut object, ciphertext).unwrap_err();
    tampered.abort();
    assert_eq!(dir_names(root), Vec::<String>::new());

    let mut aborted = workspace.open_import_stream(Path::new("."), true).unwrap();
    aborted
        .entry("partial.txt", 0o644, ImportEntryKind::File { size: 10 })
        .unwrap();
    aborted.chunk(b"1234").unwrap();
    aborted.abort();
    assert_eq!(dir_names(root), Vec::<String>::new());

    let mut short = workspace.open_import_stream(Path::new("."), true).unwrap();
    short
        .entry("short.txt", 0o644, ImportEntryKind::File { size: 10 })
        .unwrap();
    short.chunk(b"1234").unwrap();
    short.commit().unwrap_err();
    assert_eq!(dir_names(root), Vec::<String>::new());
}

#[test]
fn test_streaming_unpack_zero_spool_security_and_abort_cleanup() {
    let (scratch, workspace) = fixture();
    let root = scratch.path().join("workspace");
    assert_zero_spool_sparse_and_modes(&workspace, &root);
    assert_hostile_paths_refused_and_cleaned(&workspace, &root);
    assert_tampered_and_aborted_clean(&workspace, &root);
}
