#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs;
use std::path::PathBuf;

use cap_std::ambient_authority;
use cap_std::fs::Dir;

use super::Quiesces;
use crate::protocol::MAX_FRAME_BYTES;
use jsonrpsee_types::error::INVALID_PARAMS_CODE;

fn workspace() -> (tempfile::TempDir, Dir) {
    let scratch = tempfile::tempdir().unwrap();
    let dir = Dir::open_ambient_dir(scratch.path(), ambient_authority()).unwrap();
    (scratch, dir)
}

/// Quiesces whose committed snapshot is `generation`'s, taken of `dir` now, its
/// tick moved past every write so far.
fn committed(dir: &Dir, generation: &str) -> Quiesces {
    let mut quiesces = Quiesces::default();
    let first = quiesces.walk(dir, None, MAX_FRAME_BYTES).unwrap();
    quiesces.release(first.quiesce, Some(generation)).unwrap();
    if let Some((_, snapshot)) = quiesces.committed.as_mut() {
        snapshot.tick = (i64::MAX, 0);
    }
    quiesces
}

#[test]
fn a_walk_against_the_committed_generation_is_a_delta() {
    let (root, dir) = workspace();
    fs::write(root.path().join("a"), b"a").unwrap();
    fs::write(root.path().join("b"), b"b").unwrap();
    let mut quiesces = committed(&dir, "g1");
    fs::write(root.path().join("a"), b"aa").unwrap();
    fs::remove_file(root.path().join("b")).unwrap();

    let walked = quiesces.walk(&dir, Some("g1"), MAX_FRAME_BYTES).unwrap();

    assert!(walked.delta);
    assert_eq!(walked.roots, [PathBuf::from("a")]);
    assert_eq!(walked.removed, ["b"]);
    assert_eq!(walked.changed_bytes, 2);
}

#[test]
fn a_walk_against_another_generation_reads_everything() {
    let (root, dir) = workspace();
    fs::write(root.path().join("a"), b"abc").unwrap();
    let mut quiesces = committed(&dir, "g1");

    for parent in [Some("g2"), None] {
        let walked = quiesces.walk(&dir, parent, MAX_FRAME_BYTES).unwrap();
        assert!(!walked.delta);
        assert_eq!(walked.roots, [PathBuf::from(".")]);
        assert_eq!(walked.removed, Vec::<String>::new());
        assert_eq!(walked.changed_bytes, 3);
    }
}

#[test]
fn a_removed_list_past_the_frame_makes_the_walk_whole() {
    let (root, dir) = workspace();
    for index in 0..64 {
        fs::write(root.path().join(format!("file-{index:04}")), b"x").unwrap();
    }
    let mut quiesces = committed(&dir, "g1");
    for index in 0..64 {
        fs::remove_file(root.path().join(format!("file-{index:04}"))).unwrap();
    }

    // Half the frame, as three quarters, carries the answer's list: 64
    // names of 9 bytes, quoted and separated, do not fit a 1 KiB frame's 384.
    let walked = quiesces.walk(&dir, Some("g1"), 1024).unwrap();

    assert!(!walked.delta);
    assert_eq!(walked.removed, Vec::<String>::new());
}

/// A removed name that is not text has no place in the answer's list, so the
/// walk reads the whole workspace instead. Linux alone keeps such a name: the
/// file system of a Mac refuses to create it.
#[cfg(target_os = "linux")]
#[test]
fn a_removed_name_that_is_not_text_makes_the_walk_whole() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt as _;

    let (root, dir) = workspace();
    let odd = root.path().join(OsStr::from_bytes(b"caf\xe9"));
    fs::write(&odd, b"x").unwrap();
    fs::write(root.path().join("kept"), b"k").unwrap();
    let mut quiesces = committed(&dir, "g1");
    fs::remove_file(&odd).unwrap();

    let walked = quiesces.walk(&dir, Some("g1"), MAX_FRAME_BYTES).unwrap();

    assert!(!walked.delta);
    assert_eq!(walked.roots, [PathBuf::from(".")]);
    assert_eq!(walked.removed, Vec::<String>::new());
    assert_eq!(walked.changed_bytes, 1, "the whole workspace's bytes");
}

#[test]
fn a_release_without_a_generation_keeps_the_committed_snapshot() {
    let (root, dir) = workspace();
    fs::write(root.path().join("a"), b"a").unwrap();
    let mut quiesces = committed(&dir, "g1");
    fs::write(root.path().join("a"), b"changed").unwrap();
    let unpublished = quiesces.walk(&dir, Some("g1"), MAX_FRAME_BYTES).unwrap();

    quiesces.release(unpublished.quiesce, None).unwrap();
    let again = quiesces.walk(&dir, Some("g1"), MAX_FRAME_BYTES).unwrap();

    assert!(again.delta, "g1's snapshot still stands");
    assert_eq!(again.roots, [PathBuf::from("a")], "still changed since g1");
}

#[test]
fn a_committed_release_labels_the_next_parent() {
    let (root, dir) = workspace();
    fs::write(root.path().join("a"), b"a").unwrap();
    let mut quiesces = committed(&dir, "g1");
    let second = quiesces.walk(&dir, Some("g1"), MAX_FRAME_BYTES).unwrap();

    quiesces.release(second.quiesce, Some("g2")).unwrap();

    assert!(
        !quiesces
            .walk(&dir, Some("g1"), MAX_FRAME_BYTES)
            .unwrap()
            .delta
    );
    assert!(
        quiesces
            .walk(&dir, Some("g2"), MAX_FRAME_BYTES)
            .unwrap()
            .delta
    );
}

#[test]
fn a_release_of_an_unknown_quiesce_is_refused() {
    let (_root, dir) = workspace();
    let mut quiesces = committed(&dir, "g1");

    let refused = quiesces.release(99, Some("g2")).unwrap_err();

    assert_eq!(refused.rpc_code(), INVALID_PARAMS_CODE);
    assert!(quiesces.release(99, None).is_err());
}
