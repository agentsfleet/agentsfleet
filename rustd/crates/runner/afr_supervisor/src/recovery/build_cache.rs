//! Best-effort build-cache tier classification and deterministic whole-directory
//! over-cap eviction.
//!
//! Git-tracked files always stay in `required`. Untracked files inside a
//! configured cache directory pack into `build_cache` objects and evict
//! whole top-level cache directories — largest directory first, tie-breaking by
//! reverse lexicographical root — whenever logical bytes or entry count exceed
//! the configured build-cache ceiling, so resumed builds never see a half-deleted
//! directory such as a corrupted `node_modules/`.

use std::collections::{BTreeMap, BTreeSet};

use af_wire::durable_task::{BuildCacheCaps, BuildCacheSettings, CheckpointEntry};
use afr_telemetry::labels::CacheTrimReason;

/// Active build-cache classification context for one checkpoint scan.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BuildCachePolicy<'a> {
    /// Operator-configured directories and ceilings.
    pub(crate) settings: &'a BuildCacheSettings,
    /// Workspace-relative paths tracked by Git; never classified as build cache.
    pub(crate) tracked: &'a BTreeSet<String>,
}

impl BuildCachePolicy<'_> {
    /// Returns the top-most matched build-cache directory root for a file path,
    /// or `None` when the file must stay in `required`.
    pub(crate) fn file_cache_root(&self, path: &str) -> Option<String> {
        cache_root(path, false, self.settings, self.tracked)
    }

    /// Returns the top-most matched build-cache directory root for a directory
    /// path, or `None` when outside configured build-cache directories.
    pub(crate) fn dir_cache_root(&self, path: &str) -> Option<String> {
        cache_root(path, true, self.settings, self.tracked)
    }
}

/// Deterministic trim counts emitted by one build-cache trim pass.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TrimSummary {
    /// Entries dropped while build-cache logical bytes exceeded `max_bytes`.
    pub(crate) byte_cap: u64,
    /// Entries dropped while build-cache entry count exceeded `max_entries`.
    pub(crate) entry_cap: u64,
}

impl TrimSummary {
    /// Whether any build-cache entry was dropped.
    pub(crate) const fn any(self) -> bool {
        self.byte_cap > 0 || self.entry_cap > 0
    }

    /// Records bounded trim telemetry and emits a structured operator warning.
    pub(crate) fn record_and_warn(self) {
        if self.byte_cap > 0 {
            afr_telemetry::record::checkpoint_cache_trimmed(
                CacheTrimReason::ByteCap,
                self.byte_cap,
            );
        }
        if self.entry_cap > 0 {
            afr_telemetry::record::checkpoint_cache_trimmed(
                CacheTrimReason::EntryCap,
                self.entry_cap,
            );
        }
        if self.any() {
            tracing::warn!(
                event = "checkpoint_build_cache_trimmed",
                byte_cap_trimmed = self.byte_cap,
                entry_cap_trimmed = self.entry_cap,
            );
        }
    }
}

/// One candidate build-cache file considered for deterministic trimming.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CacheCandidate {
    /// Workspace-relative file path.
    pub(crate) path: String,
    /// Logical byte length of the file.
    pub(crate) size: u64,
    /// Top-most matched build-cache directory root (e.g. `"target"` or `"widget/target"`).
    pub(crate) root: String,
}

/// Outcome of deterministic over-cap build-cache selection.
#[derive(Debug, Default)]
pub(crate) struct Selection {
    /// Build-cache file paths kept within the configured ceilings.
    pub(crate) kept: BTreeSet<String>,
    /// Build-cache file paths dropped in largest-directory-first, reverse-path order.
    pub(crate) dropped: BTreeSet<String>,
    /// Cache directory roots from which at least one file was dropped.
    pub(crate) trimmed_roots: BTreeSet<String>,
    /// Counts attributed to `byte_cap` versus `entry_cap`.
    pub(crate) summary: TrimSummary,
}

/// Returns the matched cache root when `path` is untracked and sits under a
/// configured build-cache directory (never `.git`).
pub(crate) fn cache_root(
    path: &str,
    is_dir: bool,
    settings: &BuildCacheSettings,
    tracked: &BTreeSet<String>,
) -> Option<String> {
    if !settings.enabled || settings.directories.is_empty() {
        return None;
    }
    let parts: Vec<&str> = path.split('/').collect();
    if parts.contains(&".git") {
        return None;
    }
    if !is_dir && tracked.contains(path) {
        return None;
    }
    let dir_parts = if is_dir {
        parts.as_slice()
    } else {
        parts.get(..parts.len().saturating_sub(1))?
    };
    for (idx, component) in dir_parts.iter().enumerate() {
        if settings.directories.iter().any(|name| name == component) {
            return Some(parts.get(..=idx)?.join("/"));
        }
    }
    None
}

/// Deterministically selects which `build_cache` files to keep under `caps`.
///
/// When total bytes or entry count exceed `caps`, evicts whole top-level cache
/// directories (largest directory first, tie-breaking by reverse lexicographical
/// directory root) until both bounds hold, so no directory is ever left
/// half-deleted on restore (`FS09`).
pub(crate) fn select_kept(candidates: &[CacheCandidate], caps: BuildCacheCaps) -> Selection {
    let max_bytes = caps.effective_max_bytes();
    let max_entries = usize::try_from(caps.effective_max_entries()).unwrap_or(usize::MAX);
    let mut total_bytes = candidates
        .iter()
        .fold(0_u64, |sum, item| sum.saturating_add(item.size));
    let mut total_entries = candidates.len();
    if total_bytes <= max_bytes && total_entries <= max_entries {
        return Selection {
            kept: candidates.iter().map(|item| item.path.clone()).collect(),
            ..Selection::default()
        };
    }

    let mut by_root: BTreeMap<&str, (u64, Vec<&CacheCandidate>)> = BTreeMap::new();
    for item in candidates {
        let entry = by_root.entry(item.root.as_str()).or_default();
        entry.0 = entry.0.saturating_add(item.size);
        entry.1.push(item);
    }
    let mut roots: Vec<(&str, u64, Vec<&CacheCandidate>)> = by_root
        .into_iter()
        .map(|(root, (bytes, items))| (root, bytes, items))
        .collect();
    roots.sort_by(|left, right| right.1.cmp(&left.1).then_with(|| right.0.cmp(left.0)));

    let mut selection = Selection::default();
    for (root, dir_bytes, items) in roots {
        if total_bytes > max_bytes || total_entries > max_entries {
            let count = crate::byte_count(items.len());
            if total_bytes > max_bytes {
                selection.summary.byte_cap = selection.summary.byte_cap.saturating_add(count);
            } else {
                selection.summary.entry_cap = selection.summary.entry_cap.saturating_add(count);
            }
            total_bytes = total_bytes.saturating_sub(dir_bytes);
            total_entries = total_entries.saturating_sub(items.len());
            selection.trimmed_roots.insert(root.to_owned());
            for item in items {
                selection.dropped.insert(item.path.clone());
            }
        } else {
            for item in items {
                selection.kept.insert(item.path.clone());
            }
        }
    }
    selection
}

/// Drops untracked empty directory entries under `trimmed_roots` that no longer
/// have any surviving descendant in `entries`.
pub(crate) fn prune_empty_cache_dirs(
    entries: &mut BTreeMap<String, CheckpointEntry>,
    trimmed_roots: &BTreeSet<String>,
    policy: &BuildCachePolicy<'_>,
) {
    if trimmed_roots.is_empty() {
        return;
    }
    let mut non_empty_prefixes: BTreeSet<String> = BTreeSet::new();
    for (path, entry) in entries.iter() {
        if matches!(
            entry,
            CheckpointEntry::Directory { .. } | CheckpointEntry::Remove { .. }
        ) {
            continue;
        }
        let mut cursor = path.as_str();
        while let Some((parent, _)) = cursor.rsplit_once('/') {
            if !non_empty_prefixes.insert(parent.to_owned()) {
                break;
            }
            cursor = parent;
        }
    }
    entries.retain(|path, entry| {
        if !matches!(entry, CheckpointEntry::Directory { .. }) {
            return true;
        }
        let Some(root) = policy.dir_cache_root(path) else {
            return true;
        };
        if !trimmed_roots.contains(&root) {
            return true;
        }
        non_empty_prefixes.contains(path)
    });
}

#[cfg(test)]
#[path = "build_cache_tests.rs"]
mod tests;
