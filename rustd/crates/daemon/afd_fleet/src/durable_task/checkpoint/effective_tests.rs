//! The expanded base plus overlay: a removal takes its descendants, the counts
//! must agree, a file never parents a path, and links resolve within bounds.

use af_wire::durable_task::{
    BuildCacheCaps, CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointTier,
};

use super::Tree;
use crate::{Result, durable_task::DurableTaskRefusal, error::ErrorKind};

fn file(path: &str, size: u64) -> CheckpointEntry {
    CheckpointEntry::File(CheckpointFile {
        path: path.to_owned(),
        executable: false,
        size,
        content: CheckpointContent::Chunked {
            objects: Vec::new(),
        },
        tier: CheckpointTier::Required,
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

#[test]
fn build_cache_caps_are_enforced_independently_of_required_entries() {
    let mut tree = Tree::new(BuildCacheCaps {
        enabled: true,
        max_bytes: 100,
        max_entries: 2,
    });
    assert_eq!(outcome(tree.apply(file("src/main.rs", 500))), Ok(()));
    let cache = |path: &str, size: u64| {
        CheckpointEntry::File(CheckpointFile {
            path: path.to_owned(),
            executable: false,
            size,
            tier: CheckpointTier::BuildCache,
            content: CheckpointContent::Chunked {
                objects: Vec::new(),
            },
        })
    };
    assert_eq!(outcome(tree.apply(cache("target/a", 60))), Ok(()));
    assert_eq!(outcome(tree.apply(cache("target/b", 40))), Ok(()));
    assert_eq!(
        outcome(tree.apply(cache("target/c", 1))),
        Err(Some(DurableTaskRefusal::LimitExhausted)),
        "cache byte and entry caps refuse excess build cache without affecting required state"
    );
    let mut disabled = Tree::new(BuildCacheCaps {
        enabled: false,
        max_bytes: 100,
        max_entries: 2,
    });
    assert_eq!(
        outcome(disabled.apply(cache("target/a", 1))),
        Err(Some(DurableTaskRefusal::LimitExhausted))
    );

    // Removing a build-cache subtree and overwriting a build-cache entry unaccount bytes & entries.
    assert_eq!(
        outcome(tree.apply(CheckpointEntry::Remove {
            path: "target".to_owned(),
        })),
        Ok(())
    );
    assert_eq!(outcome(tree.apply(cache("target/d", 95))), Ok(()));
    assert_eq!(outcome(tree.apply(cache("target/d", 10))), Ok(()));
}

// Value: protects=a workspace of any number of files saves; fails_when=a count
// of files refuses the checkpoint; seam=one entry past the 400,000 that once
// ended it, checked whole.
#[test]
fn a_workspace_of_any_number_of_files_is_verified() {
    let files = 0..=400_000_u32;
    let tree = applied(files.map(|number| file(&format!("f{number}"), 1)).collect());

    assert_eq!(outcome(tree.verify(400_001, 400_001)), Ok(()));
}
