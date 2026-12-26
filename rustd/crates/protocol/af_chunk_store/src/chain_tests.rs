use af_wire::durable_task::{CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointTier};

use super::Resolved;

fn file(path: &str, size: u64) -> CheckpointEntry {
    CheckpointEntry::File(crate::listed(path.to_owned(), false, size))
}

fn directory(path: &str) -> CheckpointEntry {
    CheckpointEntry::Directory {
        path: path.to_owned(),
    }
}

fn remove(path: &str) -> CheckpointEntry {
    CheckpointEntry::Remove {
        path: path.to_owned(),
    }
}

/// Builds the tree `manifests` resolve to, applied in order.
fn resolved(manifests: &[Vec<CheckpointEntry>]) -> Resolved {
    let mut tree = Resolved::default();
    for entry in manifests.iter().flatten() {
        tree.apply(entry.clone());
    }
    tree
}

#[test]
fn a_delta_chain_resolves_to_the_tree_a_full_manifest_lists() {
    let full = vec![
        directory("a"),
        file("a/one", 1),
        file("a/two", 2),
        file("b", 3),
    ];
    let first = vec![file("a/two", 20), remove("b"), file("c", 4)];
    let second = vec![remove("a"), directory("a"), file("a/three", 5)];
    let chain = resolved(&[full, first, second]);
    let scanned = resolved(&[vec![directory("a"), file("a/three", 5), file("c", 4)]]);
    assert_eq!(chain, scanned);
}

#[test]
fn a_removal_drops_everything_below_its_path_and_nothing_beside_it() {
    let tree = resolved(&[
        vec![
            directory("a"),
            file("a/x", 1),
            directory("a/b"),
            file("a/b/y", 1),
        ],
        vec![file("ab", 1), file("a.txt", 1)],
        vec![remove("a")],
    ]);
    let paths: Vec<_> = tree.entries().keys().map(String::as_str).collect();
    assert_eq!(paths, ["a.txt", "ab"]);
}

#[test]
fn a_path_that_changed_kind_resolves_to_its_new_kind() {
    let tree = resolved(&[
        vec![file("a", 1)],
        vec![directory("a"), file("a/x", 2)],
        vec![file("a", 3), remove("a/x")],
    ]);
    assert_eq!(tree, resolved(&[vec![file("a", 3)]]));
}

// Value: protects=a workspace of any number of files restores; fails_when=a
// count of entries refuses the tree; seam=a tree of 400,001 entries, more than
// a large workspace holds.
#[test]
fn a_tree_holds_any_number_of_entries() {
    let mut tree = Resolved::default();
    for number in 0..=400_000 {
        tree.apply(directory(&number.to_string()));
    }
    assert_eq!(tree.entries().len(), 400_001);
}

fn content(path: &str, size: u64, content: CheckpointContent) -> CheckpointEntry {
    CheckpointEntry::File(CheckpointFile {
        path: path.to_owned(),
        executable: false,
        size,
        content,
        tier: CheckpointTier::Required,
    })
}

fn packed(path: &str, bundle: &str, offset: u32) -> CheckpointEntry {
    let content_of = CheckpointContent::Packed {
        bundle_object_id: bundle.to_owned(),
        offset,
        length: 4,
    };
    content(path, 4, content_of)
}

fn chunked(path: &str, objects: &[&str]) -> CheckpointEntry {
    let objects = objects.iter().map(|&object| object.to_owned()).collect();
    content(path, 8, CheckpointContent::Chunked { objects })
}

#[test]
fn a_restore_reads_each_bundle_once_for_the_files_that_share_it() {
    let mut tree = Resolved::default();
    for entry in [
        packed("a", "B1", 0),
        packed("b", "B1", 4),
        content(
            "c",
            0,
            CheckpointContent::Chunked {
                objects: Vec::new(),
            },
        ),
        chunked("d", &["X", "X"]),
        packed("e", "B1", 8),
        packed("f", "B2", 0),
        packed("g", "B1", 12),
        directory("h"),
    ] {
        tree.apply(entry);
    }

    let order: Vec<&str> = tree.read_order().map(String::as_str).collect();

    // B1 serves a, b and e: a chunked file between them takes its own
    // objects and leaves the bundle held. A file's repeated chunk is read
    // twice, and B1 is read again once B2 took its place.
    assert_eq!(order, ["B1", "X", "X", "B2", "B1"]);
}
