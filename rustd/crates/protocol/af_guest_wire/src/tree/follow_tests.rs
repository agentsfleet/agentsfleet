#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs;
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};

use cap_std::ambient_authority;
use cap_std::fs::Dir;

use super::super::identity;
use super::super::model_tests::{bound, by_path};
use super::super::track::{Touches, Tracked};
use super::super::walk::{Snapshot, walk_at};
use super::{Followed, follow};
use crate::tree::Touched;

/// A tick past every write a test makes.
const LATER: identity::Tick = (i64::MAX, 0);

fn workspace() -> (tempfile::TempDir, Dir) {
    let scratch = tempfile::tempdir().unwrap();
    let dir = Dir::open_ambient_dir(scratch.path(), ambient_authority()).unwrap();
    (scratch, dir)
}

/// What a walk of every entry keeps, taken past every write so far.
fn snapshot(dir: &Dir) -> Snapshot {
    walk_at(dir, None, LATER).unwrap().snapshot
}

/// The walk of `touched` against `before`; none when it does not fit.
fn followed(dir: &Dir, before: &Snapshot, touched: Vec<Touched>) -> Option<Followed> {
    let mut record = Touches::default();
    record.take(0, Tracked::Touched(touched));
    follow(dir, before, &record, LATER).unwrap()
}

/// `before` as `found` leaves it, which a walk of every entry must equal.
fn applied(mut before: Snapshot, found: Followed) -> Snapshot {
    found.patch.apply(&mut before);
    before
}

fn paths(found: &[PathBuf]) -> Vec<&str> {
    found.iter().map(|path| path.to_str().unwrap()).collect()
}

#[test]
fn a_directory_whose_name_was_rebound_is_read_whole_against_the_snapshot() {
    let (root, dir) = workspace();
    fs::create_dir(root.path().join("build")).unwrap();
    fs::write(root.path().join("build/old"), b"old").unwrap();
    fs::write(root.path().join("build/same"), b"same").unwrap();
    let before = snapshot(&dir);
    // Another directory under the same name: what the removed one held is
    // reported under a directory that no longer exists, so not at all.
    fs::remove_dir_all(root.path().join("build")).unwrap();
    fs::create_dir_all(root.path().join("build/deeper")).unwrap();
    fs::write(root.path().join("build/same"), b"same").unwrap();
    fs::write(root.path().join("build/deeper/new"), b"12345").unwrap();

    let found = followed(&dir, &before, vec![bound(Path::new("build"))]).unwrap();

    assert_eq!(paths(&found.roots), ["build/deeper", "build/same"]);
    assert_eq!(paths(&found.removed), ["build/old"]);
    assert_eq!(found.changed_bytes, 9);
    assert_eq!(found.entries, 4, "the directory, and the three below it");
    assert_eq!(applied(before, found), snapshot(&dir));
}

#[test]
fn a_touched_inode_has_every_name_the_snapshot_holds_read_again() {
    let (root, dir) = workspace();
    fs::create_dir(root.path().join("d")).unwrap();
    fs::write(root.path().join("first"), b"one").unwrap();
    fs::hard_link(root.path().join("first"), root.path().join("d/second")).unwrap();
    fs::write(root.path().join("alone"), b"alone").unwrap();
    let before = snapshot(&dir);
    fs::write(root.path().join("first"), b"three").unwrap();
    let inode = fs::metadata(root.path().join("first")).unwrap().ino();

    // Reported by its inode alone, as a write through a name since removed.
    let by_inode = Touched {
        path: None,
        inode: Some(inode),
        bound: false,
        held: false,
    };
    let found = followed(&dir, &before, vec![by_inode]).unwrap();

    assert_eq!(paths(&found.roots), ["d/second", "first"]);
    assert_eq!(found.changed_bytes, 10);
    assert_eq!(found.entries, 2);
    assert_eq!(applied(before, found), snapshot(&dir));
}

#[test]
fn a_file_with_another_name_changed_through_one_changes_under_both() {
    let (root, dir) = workspace();
    fs::write(root.path().join("a"), b"one").unwrap();
    fs::hard_link(root.path().join("a"), root.path().join("b")).unwrap();
    let before = snapshot(&dir);
    fs::write(root.path().join("a"), b"three").unwrap();

    // The tracker names one path; the walk finds the other by link count.
    let found = followed(&dir, &before, vec![by_path(Path::new("a"))]).unwrap();

    assert_eq!(paths(&found.roots), ["a", "b"]);
    assert_eq!(applied(before, found), snapshot(&dir));
}

#[test]
fn an_entry_the_tick_rule_distrusts_is_read_again_untouched() {
    let (root, dir) = workspace();
    fs::write(root.path().join("racy"), b"12").unwrap();
    fs::write(root.path().join("trusted"), b"12").unwrap();
    // A walk begun on a tick no later than the file's last change.
    let before = walk_at(&dir, None, (0, 0)).unwrap().snapshot;
    let mut trusting = before.clone();
    trusting.racy.clear();

    let distrusted = followed(&dir, &before, Vec::new()).unwrap();
    let trusted = followed(&dir, &trusting, Vec::new()).unwrap();

    assert_eq!(paths(&distrusted.roots), ["racy", "trusted"]);
    assert_eq!(distrusted.changed_bytes, 4);
    assert_eq!(trusted.entries, 0, "nothing names them");
}

#[test]
fn a_directory_replaced_by_a_file_takes_what_it_held_with_it() {
    let (root, dir) = workspace();
    fs::create_dir_all(root.path().join("d/sub")).unwrap();
    fs::write(root.path().join("d/x"), b"x").unwrap();
    fs::write(root.path().join("d/sub/z"), b"z").unwrap();
    let before = snapshot(&dir);
    fs::remove_dir_all(root.path().join("d")).unwrap();
    fs::write(root.path().join("d"), b"file").unwrap();

    // The stale touch below it is dropped: nothing lies below a file.
    let touched = vec![bound(Path::new("d")), by_path(Path::new("d/x"))];
    let found = followed(&dir, &before, touched).unwrap();

    assert_eq!(paths(&found.roots), ["d"]);
    assert_eq!(paths(&found.removed), ["d/sub", "d/x"]);
    assert_eq!(found.entries, 1);
    assert_eq!(applied(before, found), snapshot(&dir));
}

#[test]
fn a_touched_path_below_no_known_directory_does_not_fit() {
    let (root, dir) = workspace();
    fs::create_dir_all(root.path().join("d/sub")).unwrap();
    fs::write(root.path().join("d/file"), b"x").unwrap();
    fs::write(root.path().join("d/sub/file"), b"x").unwrap();
    fs::write(root.path().join("plain"), b"x").unwrap();
    let before = snapshot(&dir);
    fs::remove_dir_all(root.path().join("d")).unwrap();

    // Below a directory the snapshot never held; below one it holds that
    // is gone with no touch saying so, one level down and two; and below
    // what it holds as a file.
    let unfitting = ["new/file", "d/file", "d/sub/file", "plain/x"].map(|path| {
        let found = followed(&dir, &before, vec![by_path(Path::new(path))]);
        (path, found.is_none())
    });

    assert_eq!(
        unfitting,
        [
            ("new/file", true),
            ("d/file", true),
            ("d/sub/file", true),
            ("plain/x", true)
        ]
    );
}

#[test]
fn a_directory_touched_itself_keeps_its_fields_and_is_no_root() {
    let (root, dir) = workspace();
    fs::create_dir(root.path().join("d")).unwrap();
    fs::write(root.path().join("d/file"), b"x").unwrap();
    let before = snapshot(&dir);
    fs::write(root.path().join("d/added"), b"new").unwrap();

    let touched = vec![by_path(Path::new("d")), bound(Path::new("d/added"))];
    let found = followed(&dir, &before, touched).unwrap();

    assert_eq!(paths(&found.roots), ["d/added"]);
    assert_eq!(
        found.entries, 2,
        "the directory and the new file, not d/file"
    );
    assert_eq!(applied(before, found), snapshot(&dir));
}

#[test]
fn a_touched_name_that_is_now_a_socket_is_gone_as_a_whole_walk_finds_it() {
    let (root, dir) = workspace();
    fs::write(root.path().join("was_file"), b"x").unwrap();
    let before = snapshot(&dir);
    fs::remove_file(root.path().join("was_file")).unwrap();
    let _socket = std::os::unix::net::UnixListener::bind(root.path().join("was_file")).unwrap();

    let found = followed(&dir, &before, vec![bound(Path::new("was_file"))]).unwrap();
    let whole = walk_at(&dir, Some(&before), LATER).unwrap();

    assert_eq!(paths(&found.removed), ["was_file"]);
    assert_eq!(found.removed, whole.removed);
    assert_eq!(found.roots, whole.roots);
    assert_eq!(applied(before, found), whole.snapshot);
}
