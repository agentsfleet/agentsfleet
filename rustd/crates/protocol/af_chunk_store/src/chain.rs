//! A delta chain resolved into the tree it saved.
//!
//! A generation's manifest is either full or a delta against its parent: the
//! entries that changed and a removal for each path that went. A restore
//! applies the chain's manifests in order, its full one first, and the tree
//! that results is what a full manifest of the last generation lists.
//!
//! ```text
//!   full ─► delta ─► delta ─► …     each applied over the tree before it
//!   Remove { path }                 drops the path and everything below it
//! ```

use std::collections::BTreeMap;

use af_wire::durable_task::{CheckpointContent, CheckpointEntry, CheckpointTier};

use crate::error::{Result, refused};

/// The most required entries a resolved tree holds.
///
/// Build-cache entries are capped independently by the daemon's build-cache
/// entry ceiling.
pub const MAX_ENTRIES: usize = 400_000;

/// A tree built by applying manifest entries in chain order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resolved {
    entries: BTreeMap<String, CheckpointEntry>,
    required_entries: usize,
}

impl From<BTreeMap<String, CheckpointEntry>> for Resolved {
    /// The tree an earlier resolution left, to apply more entries over.
    fn from(entries: BTreeMap<String, CheckpointEntry>) -> Self {
        let required_entries = entries.values().filter(|entry| is_required(entry)).count();
        Self {
            entries,
            required_entries,
        }
    }
}

impl Resolved {
    /// Applies one entry: a removal drops its path and everything below it,
    /// any other entry replaces what its path held.
    ///
    /// # Errors
    /// The tree's required entries outgrew [`MAX_ENTRIES`].
    pub fn apply(&mut self, entry: CheckpointEntry) -> Result<()> {
        if let CheckpointEntry::Remove { path } = entry {
            self.remove(&path);
            return Ok(());
        }
        let incoming_required = is_required(&entry);
        let prior_required = self.entries.get(entry.path()).is_some_and(is_required);
        if incoming_required && !prior_required && self.required_entries >= MAX_ENTRIES {
            return Err(refused("checkpoint overlay exceeds entry bound"));
        }
        self.entries.insert(entry.path().to_owned(), entry);
        match (prior_required, incoming_required) {
            (false, true) => self.required_entries += 1,
            (true, false) => self.required_entries = self.required_entries.saturating_sub(1),
            (false, false) | (true, true) => {}
        }
        Ok(())
    }

    /// Drops `path` and everything below it.
    pub fn remove(&mut self, path: &str) {
        if let Some(removed) = self.entries.remove(path)
            && is_required(&removed)
        {
            self.required_entries = self.required_entries.saturating_sub(1);
        }
        let prefix = format!("{path}/");
        let below: Vec<_> = self
            .entries
            .range(prefix.clone()..)
            .take_while(|(path, _)| path.starts_with(&prefix))
            .map(|(path, _)| path.clone())
            .collect();
        for path in below {
            if let Some(removed) = self.entries.remove(&path)
                && is_required(&removed)
            {
                self.required_entries = self.required_entries.saturating_sub(1);
            }
        }
    }

    /// The resolved entries, by path.
    #[must_use]
    pub const fn entries(&self) -> &BTreeMap<String, CheckpointEntry> {
        &self.entries
    }

    /// Every object a restore reads, in the order it reads them: each
    /// chunked file's objects in turn, and each bundle once for the run of
    /// packed files that share it. A chunked file names an object as often
    /// as its bytes repeat it, so only bundles are read once.
    pub fn read_order(&self) -> impl Iterator<Item = &String> + Send + '_ {
        let mut last_bundle: Option<&String> = None;
        self.entries.values().flat_map(move |entry| {
            let objects: &[String] = match entry {
                CheckpointEntry::File(file) => match &file.content {
                    CheckpointContent::Packed {
                        bundle_object_id, ..
                    } if last_bundle == Some(bundle_object_id) => &[],
                    CheckpointContent::Packed {
                        bundle_object_id, ..
                    } => {
                        last_bundle = Some(bundle_object_id);
                        std::slice::from_ref(bundle_object_id)
                    }
                    CheckpointContent::Chunked { objects } => objects,
                },
                CheckpointEntry::Directory { .. }
                | CheckpointEntry::Symlink { .. }
                | CheckpointEntry::Remove { .. } => &[],
            };
            objects.iter()
        })
    }

    /// The resolved entries, by path, taken.
    #[must_use]
    pub fn into_entries(self) -> BTreeMap<String, CheckpointEntry> {
        self.entries
    }
}

const fn is_required(entry: &CheckpointEntry) -> bool {
    !matches!(
        entry,
        CheckpointEntry::File(file) if matches!(file.tier, CheckpointTier::BuildCache)
    )
}

#[cfg(test)]
#[path = "chain_tests.rs"]
mod tests;
