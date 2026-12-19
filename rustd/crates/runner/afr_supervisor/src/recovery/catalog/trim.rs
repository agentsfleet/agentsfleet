//! Over-cap build-cache trimming and deterministic second-pass cache repacking.

use std::collections::{BTreeMap, BTreeSet};

use af_chunk_store::{Change, ChunkKey, Packer};
use af_wire::durable_task::{
    CHECKPOINT_BUILD_CACHE_KIND, CheckpointContent, CheckpointEntry, CheckpointTier,
};
use futures_util::StreamExt as _;
use tokio_util::sync::CancellationToken;

use super::{Catalog, described, descriptor};
use crate::{
    Result, error,
    recovery::{
        build_cache::{self, BuildCachePolicy, CacheCandidate},
        lineage::Lineage,
        tree::ChangeSource,
    },
};

impl Catalog {
    /// Enforces build-cache byte and entry ceilings against the resolved tree
    /// (inherited `lineage` plus newly walked entries), repacking only the kept
    /// build-cache subset when trimming occurs.
    pub(super) async fn enforce_build_cache(
        &mut self,
        source: Option<&dyn ChangeSource>,
        lineage: Option<&Lineage>,
        policy: &BuildCachePolicy<'_>,
        stop: &CancellationToken,
    ) -> Result<()> {
        let candidates = self.cache_candidates(lineage, policy);
        let selection = build_cache::select_kept(&candidates, policy.settings.caps());
        if !selection.summary.any() && !self.cache_overflowed {
            return Ok(());
        }
        self.trim = selection.summary;
        self.cache_trimmed = selection.summary.any();
        for dropped in &selection.dropped {
            self.entries.remove(dropped);
            self.files.remove(dropped);
            if lineage.is_some_and(|parent| parent.contains(dropped)) {
                self.entries.insert(
                    dropped.clone(),
                    CheckpointEntry::Remove {
                        path: dropped.clone(),
                    },
                );
            }
        }
        build_cache::prune_empty_cache_dirs(&mut self.entries, &selection.trimmed_roots, policy);
        let kept_new: BTreeSet<String> = self
            .entries
            .iter()
            .filter_map(|(path, entry)| match entry {
                CheckpointEntry::File(file) if file.tier.is_build_cache() => Some(path.clone()),
                _ => None,
            })
            .collect();
        self.strip_cache_objects();
        if !kept_new.is_empty()
            && let Some(source) = source
        {
            self.repack_kept_cache(source, &kept_new, stop).await?;
        }
        Ok(())
    }

    fn cache_candidates(
        &self,
        lineage: Option<&Lineage>,
        policy: &BuildCachePolicy<'_>,
    ) -> Vec<CacheCandidate> {
        let mut combined: BTreeMap<&str, u64> = BTreeMap::new();
        if let Some(parent) = lineage {
            for (path, size) in parent.cache_files() {
                combined.insert(path, size);
            }
        }
        for (path, entry) in &self.entries {
            match entry {
                CheckpointEntry::File(file) if file.tier.is_build_cache() => {
                    combined.insert(path.as_str(), file.size);
                }
                CheckpointEntry::Remove { .. } => {
                    let prefix = format!("{path}/");
                    combined.retain(|candidate, _| {
                        *candidate != path.as_str() && !candidate.starts_with(&prefix)
                    });
                }
                _ => {
                    combined.remove(path.as_str());
                }
            }
        }
        combined
            .into_iter()
            .filter_map(|(path, size)| {
                let root = policy
                    .file_cache_root(path)
                    .or_else(|| path.split('/').next().map(str::to_owned))?;
                Some(CacheCandidate {
                    path: path.to_owned(),
                    size,
                    root,
                })
            })
            .collect()
    }

    fn strip_cache_objects(&mut self) {
        self.chunks
            .retain(|_, chunk| chunk.descriptor.kind != CHECKPOINT_BUILD_CACHE_KIND);
        self.bundle_files.retain(|(tier, _)| !tier.is_build_cache());
        self.files.retain(|path, _| {
            !matches!(
                self.entries.get(path),
                Some(CheckpointEntry::File(file)) if file.tier.is_build_cache()
            )
        });
    }

    async fn repack_kept_cache(
        &mut self,
        source: &dyn ChangeSource,
        kept: &BTreeSet<String>,
        stop: &CancellationToken,
    ) -> Result<()> {
        let mut changes = source.changes();
        let mut packer = Packer::default();
        let mut active: Option<(String, u64, u64)> = None;
        while let Some(change) = changes.next().await {
            if stop.is_cancelled() {
                return Err(error::config("checkpoint inventory cancelled"));
            }
            match change? {
                Change::Entry(CheckpointEntry::File(file)) if kept.contains(&file.path) => {
                    close_repacked_file(&mut active)?;
                    if !af_chunk_store::packs(file.size) {
                        self.files.insert(
                            file.path.clone(),
                            CheckpointContent::Chunked {
                                objects: Vec::new(),
                            },
                        );
                    }
                    active = Some((file.path, file.size, 0));
                }
                Change::Entry(_) => {
                    close_repacked_file(&mut active)?;
                }
                Change::Chunk {
                    key: ChunkKey::File { path, index },
                    bytes,
                } => {
                    let Some((open_path, size, chunks)) = active.as_mut() else {
                        continue;
                    };
                    if *open_path != path {
                        continue;
                    }
                    if *chunks != index {
                        return Err(error::config("checkpoint chunks arrived out of order"));
                    }
                    *chunks = chunks.saturating_add(1);
                    if af_chunk_store::packs(*size) {
                        if crate::byte_count(bytes.len()) != *size {
                            return Err(error::config("checkpoint file is incomplete"));
                        }
                        if let Some(bundle) = packer
                            .add(path, &bytes)
                            .map_err(|_refused| error::config("checkpoint file cannot be packed"))?
                        {
                            let finished = tokio::task::spawn_blocking(move || {
                                described(bundle, CHECKPOINT_BUILD_CACHE_KIND)
                            });
                            self.add_bundle(CheckpointTier::BuildCache, finished.await?);
                        }
                    } else {
                        let desc = tokio::task::spawn_blocking(move || {
                            descriptor(&bytes, CHECKPOINT_BUILD_CACHE_KIND)
                        })
                        .await?;
                        self.add_repacked_chunk(&path, desc)?;
                    }
                }
            }
        }
        close_repacked_file(&mut active)?;
        if let Some(bundle) = packer.finish() {
            let finished =
                tokio::task::spawn_blocking(move || described(bundle, CHECKPOINT_BUILD_CACHE_KIND));
            self.add_bundle(CheckpointTier::BuildCache, finished.await?);
        }
        Ok(())
    }
}

fn close_repacked_file(active: &mut Option<(String, u64, u64)>) -> Result<()> {
    let Some((_path, size, chunks)) = active.take() else {
        return Ok(());
    };
    let expected = if size == 0 {
        0
    } else if af_chunk_store::packs(size) {
        1
    } else {
        size.div_ceil(crate::recovery::files::CHUNK)
    };
    if chunks != expected {
        return Err(error::config("checkpoint file is incomplete"));
    }
    Ok(())
}

#[cfg(test)]
#[path = "trim_tests.rs"]
mod trim_tests;
