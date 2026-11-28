//! Validate expanded base plus overlay, including links through other links;
//! or, for a volume's manifest, the chunks its chain names.

use crate::{Result, durable_task::DurableTaskRefusal};
use af_chunk_store::{MAX_ENTRIES, ResolvedBlocks};
use af_wire::durable_task::{CheckpointBlock, CheckpointEntry, CheckpointPage};
use std::collections::{BTreeMap, BTreeSet};

const MAX_LINKS: usize = 40;

struct Node {
    directory: bool,
    size: u64,
    target: Option<String>,
}

#[derive(Clone)]
struct Resolved {
    components: Vec<String>,
    substitutions: usize,
}

#[derive(Default)]
pub(super) struct Tree {
    nodes: BTreeMap<String, Node>,
    /// The chunks of a volume, when the manifest is one's map.
    blocks: ResolvedBlocks,
}

impl Tree {
    pub(super) fn apply(&mut self, entry: CheckpointEntry) -> Result<()> {
        let (path, node) = match entry {
            CheckpointEntry::File(file) => (
                file.path,
                Node {
                    directory: false,
                    size: file.size,
                    target: None,
                },
            ),
            CheckpointEntry::Directory { path } => (
                path,
                Node {
                    directory: true,
                    size: 0,
                    target: None,
                },
            ),
            CheckpointEntry::Symlink { path, target } => (
                path,
                Node {
                    directory: false,
                    size: 0,
                    target: Some(target),
                },
            ),
            CheckpointEntry::Remove { path } => {
                self.nodes.remove(&path);
                let prefix = format!("{path}/");
                let descendants: Vec<_> = self
                    .nodes
                    .range(prefix.clone()..)
                    .take_while(|(path, _node)| path.starts_with(&prefix))
                    .map(|(path, _node)| path.clone())
                    .collect();
                for path in descendants {
                    self.nodes.remove(&path);
                }
                return Ok(());
            }
        };
        self.nodes.insert(path, node);
        // Bound expansion even before later pages can remove or replace entries.
        if self.nodes.len() > MAX_ENTRIES {
            return Err(DurableTaskRefusal::LimitExhausted.into());
        }
        Ok(())
    }

    /// Holds the chain to the chunk size a page of blocks names: a volume
    /// is cut once, so a base, a link and a plan that name two sizes are no
    /// one volume's map.
    pub(super) fn sized(&mut self, block_bytes: Option<u64>) -> Result<()> {
        if block_bytes.is_some_and(|bytes| !self.blocks.sized(bytes)) {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
        Ok(())
    }

    /// Lays one chunk of a volume over what the chain named for it, under
    /// the bound an expanded tree is held to.
    pub(super) fn block(&mut self, block: CheckpointBlock) -> Result<()> {
        self.blocks.apply(block);
        if self.blocks.len() > MAX_ENTRIES {
            return Err(DurableTaskRefusal::LimitExhausted.into());
        }
        Ok(())
    }

    /// Applies one stored page of a generation the plan's pages are a delta
    /// through; each was checked whole when its generation committed, so only
    /// its bytes are checked again.
    pub(super) fn ancestor(&mut self, page: super::chain::ChainPage) -> Result<()> {
        let body = page
            .body
            .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
        if page.digest.as_deref() != Some(af_core::etag::sha256_hex(&body).as_str()) {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
        let contents: CheckpointPage =
            serde_json::from_slice(&body).map_err(af_core::json::Unreadable::from)?;
        let mut entries = contents.entries.into_iter();
        entries.try_for_each(|entry| self.apply(entry))?;
        self.sized(contents.block_bytes)?;
        let mut blocks = contents.blocks.into_iter();
        blocks.try_for_each(|block| self.block(block))
    }

    pub(super) fn verify(&self, expected_entries: u32, expected_bytes: u64) -> Result<()> {
        // A manifest and its chain are a tree of files or the map of a
        // volume, never both.
        if !self.nodes.is_empty() && !self.blocks.is_empty() {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
        let files = self.nodes.values();
        let bytes = files
            .map(|node| node.size)
            .chain(self.blocks.bytes())
            .try_fold(0_u64, u64::checked_add)
            .ok_or(DurableTaskRefusal::LimitExhausted)?;
        let entries = self.nodes.len() + self.blocks.len();
        if entries != usize::try_from(expected_entries).unwrap_or(usize::MAX)
            || bytes != expected_bytes
        {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
        let mut cache = BTreeMap::new();
        let mut visiting = BTreeSet::new();
        for (path, node) in &self.nodes {
            for (position, _separator) in path.match_indices('/') {
                if self
                    .nodes
                    .get(path.split_at(position).0)
                    .is_some_and(|parent| !parent.directory)
                {
                    return Err(DurableTaskRefusal::CheckpointIncompatible.into());
                }
            }
            if node.target.is_some() {
                self.resolve(path, &mut cache, &mut visiting, 0)?;
            }
        }
        Ok(())
    }

    fn resolve(
        &self,
        path: &str,
        cache: &mut BTreeMap<String, Resolved>,
        visiting: &mut BTreeSet<String>,
        depth: usize,
    ) -> Result<Resolved> {
        if let Some(resolved) = cache.get(path) {
            return Ok(resolved.clone());
        }
        if depth >= MAX_LINKS || !visiting.insert(path.to_owned()) {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
        let target = self
            .nodes
            .get(path)
            .and_then(|node| node.target.as_deref())
            .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
        let mut resolved: Vec<String> = path
            .rsplit_once('/')
            .map_or_default(|(parent, _name)| parent.split('/').map(str::to_owned).collect());
        let mut substitutions = 1_usize;
        for part in target.split('/') {
            match part {
                "" | "." => {}
                ".." => {
                    resolved
                        .pop()
                        .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
                }
                name => {
                    resolved.push(name.to_owned());
                    let current = resolved.join("/");
                    if self
                        .nodes
                        .get(&current)
                        .is_some_and(|node| node.target.is_some())
                    {
                        let link = self.resolve(&current, cache, visiting, depth + 1)?;
                        substitutions = substitutions
                            .checked_add(link.substitutions)
                            .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
                        if substitutions > MAX_LINKS {
                            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
                        }
                        resolved = link.components;
                    }
                }
            }
        }
        visiting.remove(path);
        let resolved = Resolved {
            components: resolved,
            substitutions,
        };
        cache.insert(path.to_owned(), resolved.clone());
        Ok(resolved)
    }
}

#[cfg(test)]
#[path = "effective_tests.rs"]
mod tests;
