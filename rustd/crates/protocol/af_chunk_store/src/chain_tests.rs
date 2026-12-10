use af_wire::durable_task::{CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointTier};

use super::{MAX_ENTRIES, Resolved};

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
fn resolved(manifests: &[Vec<CheckpointEntry>]) -> crate::Result<Resolved> {
    let mut tree = Resolved::default();
    for entry in manifests.iter().flatten() {
        tree.apply(entry.clone())?;
    }
    Ok(tree)
}

#[test]
fn a_delta_chain_resolves_to_the_tree_a_full_manifest_lists() -> crate::Result<()> {
    let full = vec![
        directory("a"),
        file("a/one", 1),
        file("a/two", 2),
        file("b", 3),
    ];
    let first = vec![file("a/two", 20), remove("b"), file("c", 4)];
    let second = vec![remove("a"), directory("a"), file("a/three", 5)];
    let chain = resolved(&[full, first, second])?;
    let scanned = resolved(&[vec![directory("a"), file("a/three", 5), file("c", 4)]])?;
    assert_eq!(chain, scanned);
    Ok(())
}

#[test]
fn a_removal_drops_everything_below_its_path_and_nothing_beside_it() -> crate::Result<()> {
    let tree = resolved(&[
        vec![
            directory("a"),
            file("a/x", 1),
            directory("a/b"),
            file("a/b/y", 1),
        ],
        vec![file("ab", 1), file("a.txt", 1)],
        vec![remove("a")],
    ])?;
    let paths: Vec<_> = tree.entries().keys().map(String::as_str).collect();
    assert_eq!(paths, ["a.txt", "ab"]);
    Ok(())
}

#[test]
fn a_path_that_changed_kind_resolves_to_its_new_kind() -> crate::Result<()> {
    let tree = resolved(&[
        vec![file("a", 1)],
        vec![directory("a"), file("a/x", 2)],
        vec![file("a", 3), remove("a/x")],
    ])?;
    assert_eq!(tree, resolved(&[vec![file("a", 3)]])?);
    Ok(())
}

#[test]
fn a_tree_one_entry_past_the_bound_is_refused_and_one_at_it_is_not()
-> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut tree = Resolved::default();
    for number in 0..MAX_ENTRIES {
        tree.apply(directory(&number.to_string()))?;
    }
    assert_eq!(tree.entries().len(), MAX_ENTRIES);

    // Replacing a path at the bound grows nothing, and build-cache entries are
    // counted independently of the required entry bound.
    tree.apply(file("0", 1))?;
    tree.apply(CheckpointEntry::File(CheckpointFile {
        path: "target/cache.o".to_owned(),
        executable: false,
        size: 1,
        tier: CheckpointTier::BuildCache,
        content: CheckpointContent::Chunked {
            objects: Vec::new(),
        },
    }))?;
    let failure = tree
        .apply(directory("past the bound"))
        .err()
        .ok_or("an entry past the bound was accepted")?;

    assert!(
        failure
            .to_string()
            .contains("checkpoint overlay exceeds entry bound"),
        "{failure}"
    );
    assert_eq!(
        failure.code(),
        af_core::error_code::RUN_CHECKPOINT_INCOMPATIBLE
    );
    Ok(())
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
fn a_restore_reads_each_bundle_once_for_the_files_that_share_it() -> crate::Result<()> {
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
        tree.apply(entry)?;
    }

    let order: Vec<&str> = tree.read_order().map(String::as_str).collect();

    // B1 serves a, b and e: a chunked file between them takes its own
    // objects and leaves the bundle held. A file's repeated chunk is read
    // twice, and B1 is read again once B2 took its place.
    assert_eq!(order, ["B1", "X", "X", "B2", "B1"]);
    Ok(())
}

#[test]
fn tier_downgrade_and_subtree_removal_update_required_entry_count() -> crate::Result<()> {
    let mut tree = Resolved::default();
    tree.apply(directory("dir"))?;
    tree.apply(file("dir/req.txt", 4))?;
    tree.apply(file("swap.txt", 4))?;
    // Replacing a Required path with a BuildCache file decrements required count.
    tree.apply(CheckpointEntry::File(CheckpointFile {
        path: "swap.txt".to_owned(),
        executable: false,
        size: 4,
        tier: CheckpointTier::BuildCache,
        content: CheckpointContent::Chunked {
            objects: Vec::new(),
        },
    }))?;
    // Removing a directory subtree with required descendants decrements for each child.
    tree.apply(remove("dir"))?;
    assert_eq!(tree.entries().len(), 1);
    Ok(())
}
