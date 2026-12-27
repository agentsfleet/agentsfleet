//! Unit tests for deterministic build-cache classification, trimming, and pruning.

use std::collections::{BTreeMap, BTreeSet};

use af_wire::durable_task::{
    BuildCacheCaps, BuildCacheSettings, CheckpointContent, CheckpointEntry, CheckpointFile,
    CheckpointTier,
};

use super::{
    BuildCachePolicy, CacheCandidate, TrimSummary, cache_root, prune_empty_cache_dirs, select_kept,
};

#[test]
fn tracked_files_and_git_metadata_stay_required() {
    let settings = BuildCacheSettings::default();
    let tracked = BTreeSet::from([
        "widget/dist/keep.txt".to_owned(),
        "dist/tracked.js".to_owned(),
    ]);
    assert_eq!(
        cache_root("widget/dist/keep.txt", false, &settings, &tracked),
        None
    );
    assert_eq!(
        cache_root("dist/tracked.js", false, &settings, &tracked),
        None
    );
    assert_eq!(
        cache_root("widget/.git/target/obj", false, &settings, &tracked),
        None
    );
    assert_eq!(
        cache_root("widget/target/debug/app", false, &settings, &tracked),
        Some("widget/target".to_owned())
    );
    assert_eq!(
        cache_root(
            "packages/ui/node_modules/pkg/index.js",
            false,
            &settings,
            &tracked
        ),
        Some("packages/ui/node_modules".to_owned())
    );

    let disabled = BuildCacheSettings {
        enabled: false,
        ..settings
    };
    assert_eq!(
        cache_root("widget/target/debug/app", false, &disabled, &tracked),
        None
    );
}

#[test]
fn evicts_largest_directory_whole_for_byte_cap_without_partial_trees() {
    let candidates = vec![
        CacheCandidate {
            path: "target/a.o".to_owned(),
            size: 100,
            root: "target".to_owned(),
        },
        CacheCandidate {
            path: "target/b.o".to_owned(),
            size: 100,
            root: "target".to_owned(),
        },
        CacheCandidate {
            path: "target/c.o".to_owned(),
            size: 100,
            root: "target".to_owned(),
        },
        CacheCandidate {
            path: "dist/x.js".to_owned(),
            size: 80,
            root: "dist".to_owned(),
        },
        CacheCandidate {
            path: "dist/y.js".to_owned(),
            size: 80,
            root: "dist".to_owned(),
        },
    ];
    // Total = 460; target (300) > dist (160). Cap = 260 -> drops ALL of target/
    // cleanly rather than leaving a partial target/a.o behind; keeps all of dist/.
    let selection = select_kept(
        &candidates,
        BuildCacheCaps {
            enabled: true,
            max_bytes: 260,
            max_entries: 100,
        },
    );
    assert_eq!(
        selection.summary,
        TrimSummary {
            byte_cap: 3,
            entry_cap: 0,
        }
    );
    assert_eq!(
        selection.dropped,
        BTreeSet::from([
            "target/a.o".to_owned(),
            "target/b.o".to_owned(),
            "target/c.o".to_owned(),
        ])
    );
    assert_eq!(
        selection.kept,
        BTreeSet::from(["dist/x.js".to_owned(), "dist/y.js".to_owned()])
    );
    assert_eq!(
        selection.trimmed_roots,
        BTreeSet::from(["target".to_owned()])
    );
}

#[test]
fn evicts_whole_directory_for_entry_cap_when_bytes_fit() {
    let candidates = vec![
        CacheCandidate {
            path: "node_modules/a/index.js".to_owned(),
            size: 10,
            root: "node_modules".to_owned(),
        },
        CacheCandidate {
            path: "node_modules/b/index.js".to_owned(),
            size: 10,
            root: "node_modules".to_owned(),
        },
        CacheCandidate {
            path: "node_modules/c/index.js".to_owned(),
            size: 10,
            root: "node_modules".to_owned(),
        },
        CacheCandidate {
            path: "dist/bundle.js".to_owned(),
            size: 10,
            root: "dist".to_owned(),
        },
    ];
    let selection = select_kept(
        &candidates,
        BuildCacheCaps {
            enabled: true,
            max_bytes: 1_000,
            max_entries: 1,
        },
    );
    assert_eq!(
        selection.summary,
        TrimSummary {
            byte_cap: 0,
            entry_cap: 3,
        }
    );
    assert_eq!(
        selection.dropped,
        BTreeSet::from([
            "node_modules/a/index.js".to_owned(),
            "node_modules/b/index.js".to_owned(),
            "node_modules/c/index.js".to_owned(),
        ])
    );
    assert_eq!(
        selection.kept,
        BTreeSet::from(["dist/bundle.js".to_owned()])
    );
}

#[test]
fn prunes_only_empty_directories_inside_trimmed_cache_roots() {
    let settings = BuildCacheSettings::default();
    let tracked = BTreeSet::new();
    let policy = BuildCachePolicy {
        settings: &settings,
        tracked: &tracked,
    };
    let mut entries = BTreeMap::from([
        (
            "src/empty".to_owned(),
            CheckpointEntry::Directory {
                path: "src/empty".to_owned(),
            },
        ),
        (
            "target".to_owned(),
            CheckpointEntry::Directory {
                path: "target".to_owned(),
            },
        ),
        (
            "target/kept_dir".to_owned(),
            CheckpointEntry::Directory {
                path: "target/kept_dir".to_owned(),
            },
        ),
        (
            "target/dropped_dir".to_owned(),
            CheckpointEntry::Directory {
                path: "target/dropped_dir".to_owned(),
            },
        ),
        (
            "target/kept_dir/a.o".to_owned(),
            CheckpointEntry::File(CheckpointFile {
                path: "target/kept_dir/a.o".to_owned(),
                executable: false,
                size: 10,
                tier: CheckpointTier::BuildCache,
                content: CheckpointContent::Chunked { objects: vec![] },
            }),
        ),
    ]);
    let trimmed_roots = BTreeSet::from(["target".to_owned()]);
    prune_empty_cache_dirs(&mut entries, &trimmed_roots, &policy);
    assert!(entries.contains_key("src/empty"));
    assert!(entries.contains_key("target"));
    assert!(entries.contains_key("target/kept_dir"));
    assert!(!entries.contains_key("target/dropped_dir"));
}
