//! A save's manifest, built from the changes a quiesce yields: each entry listed,
//! each chunk hashed once, then only the missing chunks uploaded.
//!
//! Small files pack into separate 4 MiB bundles per tier (`required` versus
//! `build_cache`). Untracked build caches exceeding their cap trim
//! deterministically without blocking required workspace saves.

use super::build_cache::{BuildCachePolicy, TrimSummary};
use super::files;
use super::lineage::{Lineage, View};
use super::tree::ChangeSource;
use crate::{Result, error};
use af_chunk_store::{Bundle, Member, Packer};
use af_core::id::Uuid7;
use af_wire::durable_task::{
    CheckpointContent, CheckpointEntry, CheckpointPlaintext, CheckpointTier,
};
use std::{collections::BTreeMap, sync::Arc};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

mod pages;
mod scan;
#[cfg(test)]
mod test_build;
mod trim;

/// One history chunk's key and its bytes.
pub(super) type HistoryChunk<'a> = (&'a str, Zeroizing<Vec<u8>>);

pub(super) const PLACEHOLDER: &str = "00000000-0000-7000-8000-000000000000";

/// One distinct chunk, and what is registered for it.
#[derive(Clone)]
pub(super) struct Chunk {
    pub(super) descriptor: CheckpointPlaintext,
}

impl Chunk {
    pub(super) const fn of(descriptor: CheckpointPlaintext) -> Self {
        Self { descriptor }
    }
}

impl std::fmt::Debug for Chunk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckpointChunk")
            .field("descriptor", &self.descriptor)
            .finish_non_exhaustive()
    }
}

/// The file whose chunks the changes are on.
#[derive(Debug)]
pub(super) struct Open {
    pub(super) path: String,
    pub(super) size: u64,
    pub(super) tier: CheckpointTier,
    pub(super) chunks: u64,
}

/// A finished bundle's registration, and the files it holds.
pub(super) type Described = (CheckpointPlaintext, Vec<Member>);

#[derive(Debug, Default)]
pub(super) struct Catalog {
    pub(super) chunks: BTreeMap<String, Chunk>,
    pub(super) entries: BTreeMap<String, CheckpointEntry>,
    pub(super) files: BTreeMap<String, CheckpointContent>,
    pub(super) history_chunks: Vec<(String, CheckpointPlaintext)>,
    pub(super) history: Arc<Zeroizing<Vec<u8>>>,
    pub(super) open_file: Option<Open>,
    pub(super) required_packer: Packer,
    pub(super) cache_packer: Packer,
    pub(super) bundle_files: Vec<(CheckpointTier, u32)>,
    pub(super) trim: TrimSummary,
    pub(super) cache_trimmed: bool,
    pub(super) seen_cache_bytes: u64,
    pub(super) seen_cache_entries: usize,
    pub(super) cache_overflowed: bool,
    pub(super) logical_bytes: u64,
    pub(super) entry_count: u32,
    pub(super) page_count: usize,
    pub(super) parent: Option<Uuid7>,
    pub(super) chain_pages: usize,
    pub(super) view: View,
}

impl Catalog {
    /// The most the save's unique new chunks upload under the encrypting cipher.
    pub(super) fn upload_bytes(&self) -> u64 {
        self.chunks.values().fold(0_u64, |sum, chunk| {
            sum.saturating_add(af_chunk_store::stored_ceiling(
                chunk.descriptor.size,
                af_wire::durable_task::CheckpointCipher::Aes256Gcm,
            ))
        })
    }

    /// A catalog of the whole tree `entries` lists, each file's chunks already hashed.
    pub(super) fn of_files(
        entries: BTreeMap<String, CheckpointEntry>,
        files: BTreeMap<String, CheckpointContent>,
        chunks: BTreeMap<String, Chunk>,
    ) -> Self {
        Self {
            chunks,
            entries,
            files,
            ..Self::default()
        }
    }

    /// The catalog of everything `source` yields, `history` beside it, and a
    /// removal for each of `base_paths` the source no longer lists.
    pub(super) async fn read(
        source: Option<&dyn ChangeSource>,
        history: Zeroizing<Vec<u8>>,
        base: (Vec<String>, Option<&Lineage>),
        build_cache: Option<&BuildCachePolicy<'_>>,
        ceiling: usize,
        stop: &CancellationToken,
    ) -> Result<Self> {
        let mut catalog = Self::default();
        if let Some(source) = source {
            catalog.scan_source(source, build_cache, stop).await?;
        }
        let (base_paths, lineage) = base;
        let active_lineage = match source.and_then(ChangeSource::parent) {
            Some(parent) => Some(
                lineage
                    .filter(|lineage| lineage.head() == parent)
                    .ok_or_else(|| error::config("checkpoint delta names no generation held"))?,
            ),
            None => None,
        };
        if let Some(policy) = build_cache {
            catalog
                .enforce_build_cache(source, active_lineage, policy, stop)
                .await?;
        }
        match active_lineage {
            Some(lineage) => {
                catalog.close_file()?;
                catalog.rebase(lineage, history, base_paths, ceiling)
            }
            None => catalog.finish(history, base_paths, ceiling),
        }
    }

    pub(super) fn finish(
        mut self,
        history: Zeroizing<Vec<u8>>,
        base_paths: Vec<String>,
        ceiling: usize,
    ) -> Result<Self> {
        self.close_file()?;
        // A delta can escape through a link it inherited. Rebase passes
        // the merged tree here even when it eventually writes a delta.
        super::links::validate_entries(self.entries.values())?;
        self.view = View::of(&self);
        self.count();
        for path in base_paths {
            if !self.entries.contains_key(&path) {
                self.entries
                    .insert(path.clone(), CheckpointEntry::Remove { path });
            }
        }
        self.add_history(history);
        self.page_count = self.pages(None, ceiling)?.len();
        Ok(self)
    }

    pub(super) fn count(&mut self) {
        self.logical_bytes = self
            .view
            .entries
            .values()
            .fold(0_u64, |sum, entry| match entry {
                CheckpointEntry::File(file) => sum.saturating_add(file.size),
                _ => sum,
            });
        self.entry_count = u32::try_from(self.view.entries.len()).unwrap_or(u32::MAX);
    }

    pub(super) fn add_history(&mut self, history: Zeroizing<Vec<u8>>) {
        self.history = Arc::new(history);
        for chunk in self.history.chunks(files::chunk_bytes()) {
            let desc = descriptor(chunk, "history");
            let key = key(&desc);
            self.chunks
                .entry(key.clone())
                .or_insert_with(|| Chunk::of(desc.clone()));
            self.history_chunks.push((key, desc));
        }
    }

    pub(super) fn file_chunk(&self, path: &str, index: u64) -> Option<&str> {
        let index = usize::try_from(index).ok()?;
        match self.files.get(path)? {
            CheckpointContent::Chunked { objects } => objects.get(index).map(String::as_str),
            CheckpointContent::Packed { .. } => None,
        }
    }

    /// The tier and bundle key of `path` when the save packed it into a bundle;
    /// `None` when chunked, trimmed, or absent.
    pub(super) fn packed_entry(&self, path: &str) -> Option<(CheckpointTier, &str)> {
        let Some(CheckpointContent::Packed {
            bundle_object_id, ..
        }) = self.files.get(path)
        else {
            return None;
        };
        let tier = match self.entries.get(path) {
            Some(CheckpointEntry::File(file)) => file.tier,
            _ => CheckpointTier::Required,
        };
        Some((tier, bundle_object_id.as_str()))
    }

    #[cfg(test)]
    pub(super) fn packed(&self, path: &str) -> bool {
        self.packed_entry(path).is_some()
    }
}

pub(super) fn descriptor(bytes: &[u8], kind: &str) -> CheckpointPlaintext {
    CheckpointPlaintext {
        sha256: af_core::etag::sha256_hex(bytes),
        size: crate::byte_count(bytes.len()),
        kind: kind.to_owned(),
    }
}

pub(super) fn described(bundle: Bundle, kind: &str) -> Described {
    (descriptor(&bundle.bytes, kind), bundle.members)
}

pub(super) fn bundle_key(bytes: &[u8], kind: &str) -> String {
    key(&descriptor(bytes, kind))
}

pub(super) fn key(descriptor: &CheckpointPlaintext) -> String {
    format!(
        "{}:{}:{}",
        descriptor.kind, descriptor.sha256, descriptor.size
    )
}
