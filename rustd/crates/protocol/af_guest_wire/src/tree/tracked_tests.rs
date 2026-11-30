//! A walk reads only what was touched while the record of it can be
//! trusted, and every entry, saying why, whenever it cannot.

#![expect(
    clippy::unwrap_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::fs;
use std::path::PathBuf;

use cap_std::ambient_authority;
use cap_std::fs::Dir;

use super::super::model_tests::{bound, by_path};
use super::{QuiesceWalk, Quiesces};
use crate::protocol::MAX_FRAME_BYTES;
use crate::tree::{Touched, Tracked, Whole};

fn workspace() -> (tempfile::TempDir, Dir) {
    let scratch = tempfile::tempdir().unwrap();
    let dir = Dir::open_ambient_dir(scratch.path(), ambient_authority()).unwrap();
    (scratch, dir)
}

/// Quiesces whose committed snapshot is `g1`'s, taken of `dir` now with nothing
/// reported lost.
fn committed(dir: &Dir) -> Quiesces {
    let mut quiesces = Quiesces::default();
    let first = walk(&mut quiesces, dir, None, Vec::new());
    quiesces.release(first.quiesce, Some("g1")).unwrap();
    quiesces
}

/// A walk against `parent` with `touched` drained from the tracker, begun
/// past every write so far.
fn walk(
    quiesces: &mut Quiesces,
    dir: &Dir,
    parent: Option<&str>,
    touched: Vec<Touched>,
) -> QuiesceWalk {
    let drained = Tracked::Touched(touched);
    quiesces
        .walk_at(dir, parent, MAX_FRAME_BYTES, drained, (i64::MAX, 0))
        .unwrap()
}

#[test]
fn a_tracked_walk_reads_only_the_touched_entries() {
    let (root, dir) = workspace();
    for index in 0..200 {
        fs::write(root.path().join(format!("f-{index:03}")), b"same").unwrap();
    }
    let mut quiesces = committed(&dir);
    fs::write(root.path().join("f-007"), b"changed").unwrap();
    fs::remove_file(root.path().join("f-100")).unwrap();

    let touched = vec![by_path("f-007".as_ref()), bound("f-100".as_ref())];
    let walked = walk(&mut quiesces, &dir, Some("g1"), touched);

    assert_eq!(walked.whole, None);
    assert!(walked.delta);
    assert_eq!(walked.entries, 2, "two of two hundred are read");
    assert_eq!(walked.roots, [PathBuf::from("f-007")]);
    assert_eq!(walked.removed, ["f-100"]);
    assert_eq!(walked.changed_bytes, 7);
}

#[test]
fn a_walk_with_no_tracker_or_no_record_reads_every_entry_and_says_why() {
    let (root, dir) = workspace();
    fs::write(root.path().join("a"), b"a").unwrap();
    let mut quiesces = Quiesces::default();

    let untracked = quiesces.walk(&dir, None, MAX_FRAME_BYTES).unwrap();
    let first = walk(&mut quiesces, &dir, None, Vec::new());
    quiesces.release(first.quiesce, Some("g1")).unwrap();
    let other_parent = walk(&mut quiesces, &dir, Some("g2"), Vec::new());
    let tracked = walk(&mut quiesces, &dir, Some("g1"), Vec::new());

    assert_eq!(untracked.whole, Some(Whole::Untracked));
    assert_eq!(
        first.whole,
        Some(Whole::Untracked),
        "lost until a later quiesce commits"
    );
    assert_eq!(other_parent.whole, Some(Whole::NoRecord));
    assert_eq!((tracked.whole, tracked.entries), (None, 0));
}

#[test]
fn a_tracker_that_lost_events_makes_every_walk_whole_until_one_commits() {
    let (root, dir) = workspace();
    fs::write(root.path().join("a"), b"a").unwrap();
    let mut quiesces = committed(&dir);
    let far = (i64::MAX, 0);

    let lost = Tracked::Lost(Whole::Overflowed);
    let overflowed = quiesces
        .walk_at(&dir, Some("g1"), MAX_FRAME_BYTES, lost, far)
        .unwrap();
    quiesces.release(overflowed.quiesce, None).unwrap();
    let still = walk(&mut quiesces, &dir, Some("g1"), Vec::new());
    quiesces.release(still.quiesce, Some("g2")).unwrap();
    let again = walk(&mut quiesces, &dir, Some("g2"), Vec::new());

    assert_eq!(overflowed.whole, Some(Whole::Overflowed));
    assert!(
        overflowed.delta,
        "a whole walk still exports only what changed"
    );
    assert_eq!(
        still.whole,
        Some(Whole::Overflowed),
        "nothing committed since"
    );
    assert_eq!(again.whole, None, "a walk after the loss committed");
}

#[test]
fn a_renewed_environment_makes_the_next_walk_whole() {
    let (root, dir) = workspace();
    fs::write(root.path().join("a"), b"a").unwrap();
    let mut quiesces = committed(&dir);
    let open = walk(&mut quiesces, &dir, Some("g1"), Vec::new());

    quiesces.renewed();
    quiesces.release(open.quiesce, Some("g2")).unwrap();
    let after = walk(&mut quiesces, &dir, Some("g2"), Vec::new());
    quiesces.release(after.quiesce, Some("g3")).unwrap();
    let settled = walk(&mut quiesces, &dir, Some("g3"), Vec::new());

    assert_eq!(open.whole, None);
    assert_eq!(
        after.whole,
        Some(Whole::Renewed),
        "a quiesce walked before it committed"
    );
    assert_eq!(settled.whole, None);
}

#[test]
fn a_clock_behind_the_record_makes_the_walk_whole() {
    let (root, dir) = workspace();
    fs::write(root.path().join("a"), b"a").unwrap();
    let mut quiesces = committed(&dir);

    let drained = Tracked::Touched(Vec::new());
    let walked = quiesces
        .walk_at(&dir, Some("g1"), MAX_FRAME_BYTES, drained, (0, 0))
        .unwrap();

    assert_eq!(walked.whole, Some(Whole::ClockBack));
}

#[test]
fn a_touched_path_that_does_not_fit_the_record_makes_the_walk_whole() {
    let (root, dir) = workspace();
    fs::write(root.path().join("a"), b"a").unwrap();
    let mut quiesces = committed(&dir);
    fs::create_dir(root.path().join("unseen")).unwrap();
    fs::write(root.path().join("unseen/file"), b"new").unwrap();

    // The file is reported and the directory it was made in is not.
    let unfitting = walk(
        &mut quiesces,
        &dir,
        Some("g1"),
        vec![by_path("unseen/file".as_ref())],
    );
    quiesces.release(unfitting.quiesce, None).unwrap();
    let outside = walk(
        &mut quiesces,
        &dir,
        Some("g1"),
        vec![by_path("../escaped".as_ref())],
    );

    assert_eq!(unfitting.whole, Some(Whole::Inconsistent));
    assert_eq!(unfitting.roots, [PathBuf::from("unseen")]);
    assert_eq!(outside.whole, Some(Whole::TrackerFailed));
}

#[test]
fn a_file_held_at_the_last_walk_is_read_again_though_nothing_reports_it() {
    let (root, dir) = workspace();
    fs::write(root.path().join("mapped"), b"before").unwrap();
    let mut quiesces = committed(&dir);
    let held = Touched {
        held: true,
        ..by_path("mapped".as_ref())
    };
    let holding = walk(&mut quiesces, &dir, Some("g1"), vec![held]);
    quiesces.release(holding.quiesce, Some("g2")).unwrap();
    // Written through the mapping, which then goes: no event, nothing held.
    fs::write(root.path().join("mapped"), b"after!!").unwrap();

    let next = walk(&mut quiesces, &dir, Some("g2"), Vec::new());
    quiesces.release(next.quiesce, Some("g3")).unwrap();
    let later = walk(&mut quiesces, &dir, Some("g3"), Vec::new());

    assert_eq!(holding.roots, Vec::<PathBuf>::new());
    assert_eq!(
        (next.whole, next.roots),
        (None, vec![PathBuf::from("mapped")])
    );
    assert_eq!(later.entries, 0, "let go once a later quiesce committed");
}

#[test]
fn what_an_uncommitted_walk_read_is_read_again() {
    let (root, dir) = workspace();
    fs::write(root.path().join("a"), b"a").unwrap();
    let mut quiesces = committed(&dir);
    fs::write(root.path().join("a"), b"changed").unwrap();
    let unpublished = walk(&mut quiesces, &dir, Some("g1"), vec![by_path("a".as_ref())]);

    quiesces.release(unpublished.quiesce, None).unwrap();
    let again = walk(&mut quiesces, &dir, Some("g1"), Vec::new());

    assert_eq!((again.whole, again.roots), (None, vec![PathBuf::from("a")]));
}

#[test]
fn a_quiesce_committed_behind_a_newer_one_loses_the_record() {
    let (root, dir) = workspace();
    fs::write(root.path().join("a"), b"a").unwrap();
    let mut quiesces = committed(&dir);
    let older = walk(&mut quiesces, &dir, Some("g1"), Vec::new());
    let newer = walk(&mut quiesces, &dir, Some("g1"), Vec::new());

    quiesces.release(newer.quiesce, Some("g2")).unwrap();
    quiesces.release(older.quiesce, Some("g3")).unwrap();
    let after = walk(&mut quiesces, &dir, Some("g3"), Vec::new());
    quiesces.release(after.quiesce, Some("g4")).unwrap();
    let settled = walk(&mut quiesces, &dir, Some("g4"), Vec::new());

    // The older quiesce's patch was read against `g1`, which `g2` replaced.
    assert_eq!(after.whole, Some(Whole::Unordered));
    assert!(!after.delta, "and no snapshot is its own");
    assert_eq!(settled.whole, None);
}

#[test]
fn a_tracked_walk_whose_removed_list_passes_the_frame_exports_everything() {
    let (root, dir) = workspace();
    fs::write(root.path().join("kept"), b"12345").unwrap();
    for index in 0..64 {
        fs::write(root.path().join(format!("file-{index:04}")), b"x").unwrap();
    }
    let mut quiesces = committed(&dir);
    let mut touched = Vec::new();
    for index in 0..64 {
        let name = format!("file-{index:04}");
        fs::remove_file(root.path().join(&name)).unwrap();
        touched.push(bound(name.as_ref()));
    }
    fs::write(root.path().join("fresh"), b"123").unwrap();
    touched.push(bound("fresh".as_ref()));

    let drained = Tracked::Touched(touched);
    let walked = quiesces
        .walk_at(&dir, Some("g1"), 1024, drained, (i64::MAX, 0))
        .unwrap();

    assert_eq!(walked.whole, None);
    assert!(!walked.delta);
    assert_eq!(walked.roots, [PathBuf::from(".")]);
    assert_eq!(walked.changed_bytes, 8, "every file the workspace holds");
}
