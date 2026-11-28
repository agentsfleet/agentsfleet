//! A complete manifest is verified before root and head publication: a full
//! one as it stands, a delta as what its chain resolves to, a tree of files
//! or the chunks of a volume.

use super::{TurnCheckpointRefusal, guard::TurnRunGuard, pages, row::Plan};
use crate::{Result, durable_task::checkpoint};
use af_chunk_store::{MAX_ENTRIES, Resolved, ResolvedBlocks};
use af_wire::durable_task::{CheckpointEntry, CheckpointPage};
use std::collections::{BTreeMap, BTreeSet};

pub(super) async fn validate(
    owner: &mut TurnRunGuard<'_>,
    plan: &Plan,
    digest: &str,
) -> Result<()> {
    let mut chain = ancestors(owner, plan).await?;
    let mut digests = Vec::with_capacity(plan.page_ids.len());
    let mut previous = String::new();
    let mut last_block = None;
    for id in &plan.page_ids {
        let saved = pages::selected(owner, plan, id).await?;
        // `decode` holds the page number to its stored ordinal, which
        // `pages_allocate.sql` numbers from the plan's page order.
        let page = pages::decode(&saved)?;
        pages::validate(owner, plan, &page, pages::Stored::Verified).await?;
        digests.push((
            id.to_string(),
            saved.digest.ok_or(TurnCheckpointRefusal::Incompatible)?,
        ));
        // Order runs across pages: no path at or before the last one, and
        // no chunk at or before the last one.
        let unordered = page.entries.iter().any(|entry| {
            let behind = entry.path() <= previous.as_str();
            entry.path().clone_into(&mut previous);
            behind
        }) || page.blocks.iter().any(|block| {
            let behind = last_block.is_some_and(|last| last >= block.index);
            last_block = Some(block.index);
            behind
        });
        if unordered {
            return Err(TurnCheckpointRefusal::Incompatible.into());
        }
        chain.page(page)?;
    }
    let mut contents = Contents::default();
    let resolved: Vec<_> = chain.tree.into_entries().into_values().collect();
    contents.append(&resolved)?;
    contents.volume(&chain.blocks)?;
    af_validate::checkpoint_links(
        contents
            .links
            .iter()
            .map(|(path, target)| (path.as_str(), target.as_str())),
    )
    .map_err(super::root::invalid("turn manifest link graph"))?;
    complete(plan, digest, &digests, contents.entries, contents.bytes)
}

/// What a manifest's chain resolves to: a tree of files, or the chunks of a
/// volume.
#[derive(Default)]
struct Chain {
    tree: Resolved,
    blocks: ResolvedBlocks,
}

impl Chain {
    /// Lays one page over what the chain holds so far.
    fn page(&mut self, page: CheckpointPage) -> Result<()> {
        for entry in page.entries {
            let applied = self.tree.apply(entry);
            applied.map_err(|_bound| TurnCheckpointRefusal::Limit)?;
        }
        // A volume is cut once: a chain that names two sizes maps no volume.
        if page
            .block_bytes
            .is_some_and(|bytes| !self.blocks.sized(bytes))
        {
            return Err(TurnCheckpointRefusal::Incompatible.into());
        }
        for block in page.blocks {
            self.blocks.apply(block);
        }
        // A volume's map is held to the bound a tree of files is.
        if self.blocks.len() > MAX_ENTRIES {
            return Err(TurnCheckpointRefusal::Limit.into());
        }
        Ok(())
    }
}

async fn ancestors(owner: &mut TurnRunGuard<'_>, plan: &Plan) -> Result<Chain> {
    let mut chain = Chain::default();
    if plan.parent_id.is_some() {
        checkpoint::chain::pages(&mut owner.tx, &plan.id, |page| {
            let page = pages::decode(&pages::Page {
                ordinal: page.page_number,
                digest: page.digest,
                body: page.body,
            })?;
            chain.page(page)
        })
        .await?;
    }
    Ok(chain)
}

#[derive(Default)]
struct Contents {
    directories: BTreeSet<String>,
    links: BTreeMap<String, String>,
    previous: String,
    entries: i32,
    bytes: u64,
}

impl Contents {
    fn append(&mut self, entries: &[CheckpointEntry]) -> Result<()> {
        for entry in entries {
            if entry.path() <= self.previous.as_str() {
                return Err(TurnCheckpointRefusal::Incompatible.into());
            }
            if let Some((parent, _)) = entry.path().rsplit_once('/')
                && !self.directories.contains(parent)
            {
                return Err(TurnCheckpointRefusal::Incompatible.into());
            }
            entry.path().clone_into(&mut self.previous);
            match entry {
                CheckpointEntry::Directory { path } => {
                    self.directories.insert(path.clone());
                }
                CheckpointEntry::File(file) => {
                    self.bytes = self
                        .bytes
                        .checked_add(file.size)
                        .ok_or(TurnCheckpointRefusal::Limit)?;
                }
                CheckpointEntry::Symlink { path, target } => {
                    self.links.insert(path.clone(), target.clone());
                }
                CheckpointEntry::Remove { .. } => {
                    return Err(TurnCheckpointRefusal::Incompatible.into());
                }
            }
            self.entries = self
                .entries
                .checked_add(1)
                .ok_or(TurnCheckpointRefusal::Limit)?;
        }
        Ok(())
    }

    /// Counts a volume's chunks, which a manifest names in place of files:
    /// never beside one.
    fn volume(&mut self, blocks: &ResolvedBlocks) -> Result<()> {
        if blocks.is_empty() {
            return Ok(());
        }
        if self.entries != 0 {
            return Err(TurnCheckpointRefusal::Incompatible.into());
        }
        self.entries = i32::try_from(blocks.len()).map_err(|_past| TurnCheckpointRefusal::Limit)?;
        self.bytes = blocks.bytes().ok_or(TurnCheckpointRefusal::Limit)?;
        Ok(())
    }
}

fn complete(
    plan: &Plan,
    digest: &str,
    digests: &[(String, String)],
    entries: i32,
    bytes: u64,
) -> Result<()> {
    let root = af_crypto::checkpoint_digest::manifest_root(
        digests
            .iter()
            .map(|(id, digest)| (id.as_str(), digest.as_str())),
    );
    if root != digest
        || entries != plan.entry_count
        || i64::try_from(bytes).ok() != Some(plan.logical_bytes)
    {
        return Err(TurnCheckpointRefusal::Incompatible.into());
    }
    Ok(())
}

#[cfg(test)]
#[path = "manifest_tests.rs"]
mod tests;
