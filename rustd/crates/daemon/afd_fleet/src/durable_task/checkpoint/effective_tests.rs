//! The expanded base plus overlay: a removal takes its descendants, the counts
//! must agree, a file never parents a path, and links resolve within bounds.

use af_wire::durable_task::{CheckpointEntry, CheckpointFile};

use super::Tree;
use crate::{Result, durable_task::DurableTaskRefusal, error::ErrorKind};

fn file(path: &str, size: u64) -> CheckpointEntry {
    CheckpointEntry::File(CheckpointFile {
        path: path.to_owned(),
        executable: false,
        size,
        objects: Vec::new(),
    })
}

fn directory(path: &str) -> CheckpointEntry {
    CheckpointEntry::Directory {
        path: path.to_owned(),
    }
}

fn link(path: &str, target: &str) -> CheckpointEntry {
    CheckpointEntry::Symlink {
        path: path.to_owned(),
        target: target.to_owned(),
    }
}

/// The refusal a result carries, `Err(None)` for any failure that is not one.
fn outcome(result: Result<()>) -> core::result::Result<(), Option<DurableTaskRefusal>> {
    result.map_err(|error| match error.kind() {
        ErrorKind::DurableTaskRefused { reason } => Some(*reason),
        _ => None,
    })
}

/// Every entry applied in order; each application must succeed.
fn applied(entries: Vec<CheckpointEntry>) -> Tree {
    let mut tree = Tree::default();
    for entry in entries {
        let path = entry.path().to_owned();
        assert_eq!(outcome(tree.apply(entry)), Ok(()), "{path}");
    }
    tree
}

#[test]
fn a_removal_takes_the_entry_and_its_descendants_but_not_a_prefixed_sibling() {
    let tree = applied(vec![
        directory("d"),
        file("d/f", 3),
        file("d/g/h", 2),
        file("d2", 1),
        file("e", 5),
        CheckpointEntry::Remove {
            path: "d".to_owned(),
        },
    ]);

    assert_eq!(outcome(tree.verify(2, 6)), Ok(()));
    assert_eq!(
        outcome(tree.verify(3, 6)),
        Err(Some(DurableTaskRefusal::CheckpointIncompatible)),
        "the removed entries no longer count"
    );
    assert_eq!(
        outcome(tree.verify(2, 11)),
        Err(Some(DurableTaskRefusal::CheckpointIncompatible)),
        "the removed bytes no longer count"
    );
}

#[test]
fn a_file_or_link_never_parents_another_path() {
    let under_directory = applied(vec![directory("a"), file("a/b", 1)]);
    let under_file = applied(vec![file("a", 1), file("a/b", 1)]);
    let under_link = applied(vec![link("l", "d"), directory("d"), file("l/x", 1)]);

    assert_eq!(outcome(under_directory.verify(2, 1)), Ok(()));
    assert_eq!(
        outcome(under_file.verify(2, 2)),
        Err(Some(DurableTaskRefusal::CheckpointIncompatible))
    );
    assert_eq!(
        outcome(under_link.verify(3, 1)),
        Err(Some(DurableTaskRefusal::CheckpointIncompatible))
    );
}

/// `a` resolves through `b`, so `b` is already resolved when the walk reaches
/// it; empty and `.` components change nothing.
#[test]
fn a_link_through_another_link_resolves() {
    let tree = applied(vec![
        link("a", "./b//f"),
        link("b", "d"),
        directory("d"),
        file("d/f", 3),
    ]);

    assert_eq!(outcome(tree.verify(4, 3)), Ok(()));
}

#[test]
fn a_link_cycle_is_incompatible() {
    let tree = applied(vec![link("a", "b"), link("b", "a")]);

    assert_eq!(
        outcome(tree.verify(2, 0)),
        Err(Some(DurableTaskRefusal::CheckpointIncompatible))
    );
}

/// `a` counts one substitution for itself and one for every pass through `s`:
/// thirty-nine passes reach the forty-link bound, forty pass it.
#[test]
fn a_target_past_forty_substitutions_is_incompatible() {
    let within = applied(vec![link("a", &["s"; 39].join("/")), link("s", ".")]);
    let past = applied(vec![link("a", &["s"; 40].join("/")), link("s", ".")]);

    assert_eq!(outcome(within.verify(2, 0)), Ok(()));
    assert_eq!(
        outcome(past.verify(2, 0)),
        Err(Some(DurableTaskRefusal::CheckpointIncompatible))
    );
}

fn block(index: u64, size: u64) -> af_wire::durable_task::CheckpointBlock {
    af_wire::durable_task::CheckpointBlock {
        index,
        size,
        sha256: "0".repeat(64),
        object: "0198f0c2-7a3e-7c1d-9b2e-000000000061".to_owned(),
    }
}

/// A volume's manifest is counted by the chunks its chain names, a delta's
/// chunk over its parent's, and its bytes are theirs together.
#[test]
fn a_volumes_chunks_are_counted_once_at_their_latest_length() -> Result<()> {
    let mut tree = Tree::default();
    tree.block(block(0, 8))?;
    tree.block(block(3, 8))?;
    tree.block(block(3, 2))?;

    tree.verify(2, 10)?;
    assert!(tree.verify(3, 10).is_err(), "one chunk too many");
    assert!(tree.verify(2, 16).is_err(), "the replaced chunk's bytes");
    Ok(())
}

/// A manifest and its chain list a workspace's files or a volume's chunks,
/// never both.
#[test]
fn a_chain_of_files_and_chunks_together_is_refused() -> Result<()> {
    let mut tree = Tree::default();
    tree.apply(file("a", 1))?;
    tree.block(block(0, 1))?;

    let refused = outcome(tree.verify(2, 2));

    assert_eq!(
        refused,
        Err(Some(DurableTaskRefusal::CheckpointIncompatible))
    );
    Ok(())
}

/// A volume is cut once: a chain whose pages name two chunk sizes, or one
/// no volume is cut into, is refused, and pages of one size are one map.
#[test]
fn a_chain_of_two_chunk_sizes_is_refused() -> Result<()> {
    const MIB: u64 = 1024 * 1024;
    let mut tree = Tree::default();
    tree.sized(None)?;
    tree.sized(Some(MIB))?;
    tree.block(block(0, 8))?;
    tree.sized(Some(MIB))?;

    let recut = outcome(tree.sized(Some(8 * MIB)));
    let miscut = outcome(Tree::default().sized(Some(3 * MIB)));

    let refused = Err(Some(DurableTaskRefusal::CheckpointIncompatible));
    assert_eq!((recut, miscut), (refused, refused));
    tree.verify(1, 8)
}
