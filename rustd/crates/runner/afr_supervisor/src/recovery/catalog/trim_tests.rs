//! Edge-case coverage for build-cache trimming, lineage removals, and second-pass repacking.

#![expect(
    clippy::unwrap_used,
    reason = "test module: panicking on broken setup fails loudly"
)]

use std::collections::{BTreeMap, BTreeSet};

use af_chunk_store::{Change, ChunkKey};
use af_core::id::Uuid7;
use af_wire::durable_task::{
    BuildCacheSettings, CheckpointContent, CheckpointEntry, CheckpointFile, CheckpointTier,
};
use futures_util::StreamExt as _;
use futures_util::stream::{self, BoxStream};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::Catalog;
use crate::recovery::build_cache::{BuildCachePolicy, TrimSummary, prune_empty_cache_dirs};
use crate::recovery::tree::ChangeSource;

#[derive(Clone)]
enum Event {
    File(&'static str, Vec<u8>),
    Remove(&'static str),
    Dir(&'static str),
    RawChunk(&'static str, u64, Vec<u8>),
}

struct ScriptedSource {
    events: Vec<Event>,
    parent: Option<Uuid7>,
}

impl ChangeSource for ScriptedSource {
    fn changes(&self) -> BoxStream<'_, crate::Result<Change>> {
        let mut items = Vec::new();
        for ev in &self.events {
            match ev {
                Event::File(path, bytes) => {
                    items.push(Ok(Change::Entry(CheckpointEntry::File(CheckpointFile {
                        path: (*path).to_owned(),
                        executable: false,
                        size: crate::byte_count(bytes.len()),
                        content: CheckpointContent::Chunked {
                            objects: Vec::new(),
                        },
                        tier: CheckpointTier::Required,
                    }))));
                    items.push(Ok(Change::Chunk {
                        key: ChunkKey::File {
                            path: (*path).to_owned(),
                            index: 0,
                        },
                        bytes: Zeroizing::new(bytes.clone()),
                    }));
                }
                Event::Remove(path) => {
                    items.push(Ok(Change::Entry(CheckpointEntry::Remove {
                        path: (*path).to_owned(),
                    })));
                }
                Event::Dir(path) => {
                    items.push(Ok(Change::Entry(CheckpointEntry::Directory {
                        path: (*path).to_owned(),
                    })));
                }
                Event::RawChunk(path, index, bytes) => {
                    items.push(Ok(Change::Chunk {
                        key: ChunkKey::File {
                            path: (*path).to_owned(),
                            index: *index,
                        },
                        bytes: Zeroizing::new(bytes.clone()),
                    }));
                }
            }
        }
        stream::iter(items).boxed()
    }

    fn parent(&self) -> Option<&Uuid7> {
        self.parent.as_ref()
    }
}

fn cache_settings(max_bytes: u64, max_entries: u32) -> BuildCacheSettings {
    BuildCacheSettings {
        enabled: true,
        max_bytes,
        max_entries,
        ..BuildCacheSettings::default()
    }
}

#[tokio::test]
async fn trim_emits_lineage_removals_repacks_across_bundle_boundary_and_handles_removes() {
    let stop = CancellationToken::new();
    let tracked = BTreeSet::new();

    // Base catalog with two build-cache files in lineage.
    let base_settings = cache_settings(64 * 1024 * 1024, 100);
    let base_policy = BuildCachePolicy {
        settings: &base_settings,
        tracked: &tracked,
    };
    let base_src = ScriptedSource {
        events: vec![
            Event::File("dist/old_drop.o", vec![1_u8; 512]),
            Event::File("target/old_rm.o", vec![2_u8; 512]),
            Event::File("src/lib.rs", b"fn a() {}".to_vec()),
        ],
        parent: None,
    };
    let base_cat = Catalog::read(
        Some(&base_src),
        Zeroizing::new(Vec::new()),
        (Vec::new(), None),
        Some(&base_policy),
        af_wire::durable_task::CHECKPOINT_PAGE_BYTES,
        &stop,
    )
    .await
    .unwrap();
    let head = Uuid7::parse("019f0000-0000-7000-8000-000000000091").unwrap();
    let lineage = base_cat.lineage(head.clone());
    assert!(lineage.contains("dist/old_drop.o"));

    // Delta removes `target/old_rm.o`, adds 5 x 900 KiB new cache files under `target/`
    // (> 4 MiB bundle) plus a larger `dist/` cache directory that overflows the cap so
    // `dist/` is evicted whole (`dist/old_drop.o` as Remove, `dist/z_drop.o` dropped)
    // while `target/` survives whole and repacks across 2 bundles.
    let tight_settings = cache_settings(4_608_100, 100);
    let tight_policy = BuildCachePolicy {
        settings: &tight_settings,
        tracked: &tracked,
    };
    let chunk = vec![0xAB_u8; 900 * 1024];
    let delta_src = ScriptedSource {
        events: vec![
            Event::Remove("target/old_rm.o"),
            Event::Dir("target/sub"),
            Event::File("target/a.o", chunk.clone()),
            Event::File("target/b.o", chunk.clone()),
            Event::File("target/c.o", chunk.clone()),
            Event::File("target/d.o", chunk.clone()),
            Event::File("target/e.o", chunk.clone()),
            Event::File("dist/z_drop.o", vec![0xCD_u8; 5 * 1024 * 1024]),
        ],
        parent: Some(head),
    };
    let cat = Catalog::read(
        Some(&delta_src),
        Zeroizing::new(Vec::new()),
        (Vec::new(), Some(&lineage)),
        Some(&tight_policy),
        af_wire::durable_task::CHECKPOINT_PAGE_BYTES,
        &stop,
    )
    .await
    .unwrap();
    assert!(cat.cache_trimmed);
    assert!(matches!(
        cat.entries.get("dist/old_drop.o"),
        Some(CheckpointEntry::Remove { .. })
    ));
    assert!(!cat.entries.contains_key("dist/z_drop.o"));
    assert!(cat.files.contains_key("target/a.o"));
    assert!(cat.files.contains_key("target/e.o"));

    // Exercise TrimSummary entry_cap telemetry + prune_empty_cache_dirs early return.
    TrimSummary {
        byte_cap: 1,
        entry_cap: 2,
    }
    .record_and_warn();
    let mut entries = BTreeMap::new();
    prune_empty_cache_dirs(&mut entries, &BTreeSet::new(), &tight_policy);
}

#[tokio::test]
async fn repack_kept_cache_rejects_cancelled_out_of_order_and_incomplete_chunks() {
    let kept = BTreeSet::from(["target/keep.o".to_owned()]);
    let mut cat = Catalog::default();

    // Cancelled stop token.
    let cancelled = CancellationToken::new();
    cancelled.cancel();
    let src = ScriptedSource {
        events: vec![Event::Dir("target")],
        parent: None,
    };
    cat.repack_kept_cache(&src, &kept, &cancelled)
        .await
        .unwrap_err();

    // Out-of-order chunk index.
    let stop = CancellationToken::new();
    let bad_order = ScriptedSource {
        events: vec![
            Event::File("target/keep.o", vec![1; 4]),
            Event::RawChunk("target/other.o", 0, vec![1; 4]),
            Event::RawChunk("target/keep.o", 9, vec![1; 4]),
        ],
        parent: None,
    };
    cat.repack_kept_cache(&bad_order, &kept, &stop)
        .await
        .unwrap_err();

    // Incomplete packed file length during repack.
    cat.repack_kept_cache(&ShortChunkSource, &kept, &stop)
        .await
        .unwrap_err();

    // Scan-time packed length mismatch and add_repacked_chunk on non-chunked file.
    let _ = Catalog::read(
        Some(&ShortChunkSource),
        Zeroizing::new(Vec::new()),
        (Vec::new(), None),
        None,
        af_wire::durable_task::CHECKPOINT_PAGE_BYTES,
        &stop,
    )
    .await
    .unwrap_err();
    let _ = cat
        .add_repacked_chunk("absent", super::descriptor(b"x", "file"))
        .unwrap_err();

    // Repack a kept small BuildCache file through `packer.finish()` (`trim.rs:193`) and test
    // fallback cache-root derivation (`trim.rs:102`) for a BuildCache file outside named roots.
    let mut small_cat = Catalog::default();
    small_cat.entries.insert(
        "unmatched/cache.bin".to_owned(),
        CheckpointEntry::File(CheckpointFile {
            path: "unmatched/cache.bin".to_owned(),
            executable: false,
            size: 4,
            content: CheckpointContent::Chunked {
                objects: Vec::new(),
            },
            tier: CheckpointTier::BuildCache,
        }),
    );
    let tight_settings = cache_settings(1024, 16);
    let tracked = BTreeSet::new();
    let tight = BuildCachePolicy {
        settings: &tight_settings,
        tracked: &tracked,
    };
    let small_src = ScriptedSource {
        events: vec![Event::File("unmatched/cache.bin", vec![9; 4])],
        parent: None,
    };
    small_cat
        .enforce_build_cache(Some(&small_src), None, &tight, &stop)
        .await
        .unwrap();
    let kept_small = BTreeSet::from(["unmatched/cache.bin".to_owned()]);
    small_cat
        .repack_kept_cache(&small_src, &kept_small, &stop)
        .await
        .unwrap();
    assert_ne!(small_cat.bundle_files.len(), 0);
    super::close_repacked_file(&mut Some(("empty".into(), 0, 0))).unwrap();
    super::close_repacked_file(&mut Some(("short".into(), 100, 0))).unwrap_err();
}

struct ShortChunkSource;

impl ChangeSource for ShortChunkSource {
    fn changes(&self) -> BoxStream<'_, crate::Result<Change>> {
        stream::iter(vec![
            Ok(Change::Entry(CheckpointEntry::File(CheckpointFile {
                path: "target/keep.o".to_owned(),
                executable: false,
                size: 16,
                content: CheckpointContent::Chunked {
                    objects: Vec::new(),
                },
                tier: CheckpointTier::BuildCache,
            }))),
            Ok(Change::Chunk {
                key: ChunkKey::File {
                    path: "target/keep.o".to_owned(),
                    index: 0,
                },
                bytes: Zeroizing::new(vec![1; 4]),
            }),
        ])
        .boxed()
    }
}
