//! A durable task's checkpoint as its restore reads it: the retained base,
//! every chain link and the plan's own pages, each checked against its root
//! before any of it is applied, then each object under the task's pin.

use af_chunk_store::Resolved;
use af_core::id::Uuid7;
use af_wire::durable_task::{CHECKPOINT_PAGE_BYTES, CheckpointEntry, CheckpointReadQuery};
use zeroize::Zeroizing;

use super::{Custody, Volume, links_inside};
use crate::recovery::Session;
use crate::recovery::catalog::{Retained, RetainedBlock};
use crate::{Result, error};

/// A durable task's restore custody, and what its tree's read found beside
/// the tree.
#[derive(Debug)]
pub(in crate::recovery) struct TaskReading<'s, 'a> {
    /// The task's restore pin and the calls made under it.
    pub(in crate::recovery) session: &'s mut Session<'a>,
    /// The plan's own history objects, once its tree is read.
    pub(in crate::recovery) history: Vec<String>,
    /// What the retained base names, once its manifest is read.
    pub(in crate::recovery) retained: Retained,
}

impl<'s, 'a> TaskReading<'s, 'a> {
    /// A restore read under `session`'s pin, nothing read yet.
    pub(in crate::recovery) const fn new(session: &'s mut Session<'a>) -> Self {
        Self {
            session,
            history: Vec::new(),
            retained: Retained {
                paths: Vec::new(),
                blocks: Vec::new(),
                block_bytes: None,
            },
        }
    }
}

impl Custody for TaskReading<'_, '_> {
    /// The plan's tree of files.
    async fn tree(&mut self) -> Result<Resolved> {
        let (tree, volume) = self.manifests().await?;
        if !volume.blocks.is_empty() {
            return Err(error::config(
                "checkpoint manifest maps a volume, not files",
            ));
        }
        Ok(tree)
    }

    /// The volume the plan's manifests map, when they list its chunks.
    async fn volume(&mut self) -> Result<Volume> {
        let (tree, volume) = self.manifests().await?;
        if !tree.entries().is_empty() {
            return Err(error::config(
                "checkpoint manifest lists files, not a volume",
            ));
        }
        Ok(volume)
    }

    /// Custody is proved once more after the window lands in memory, so the
    /// next step starts under a live pin. Each chunk is dropped as it is
    /// copied out, so the window is never held twice.
    async fn read(&mut self, objects: &[String]) -> Result<Vec<Zeroizing<Vec<u8>>>> {
        let chunks = self.session.download_batch(objects).await?;
        self.session.renew().await?;
        Ok(chunks
            .into_iter()
            .map(|chunk| Zeroizing::new(chunk.expose().to_vec()))
            .collect())
    }
}

impl TaskReading<'_, '_> {
    /// Reads the session's manifests once, keeping the history and base
    /// paths they name. Custody is proved once more after, so a checkpoint
    /// with no chunk to read lands only under a live pin.
    async fn manifests(&mut self) -> Result<(Resolved, Volume)> {
        let (read, history, retained) = self.session.manifest().await?;
        links_inside(&read.tree)?;
        self.session.renew().await?;
        self.history = history;
        self.retained = retained;
        Ok((read.tree, read.volume))
    }
}

/// What a session's manifests resolve to as they are read, base first: a
/// tree of files, or a volume's chunks.
#[derive(Debug, Default)]
pub(in crate::recovery) struct Manifests {
    pub(in crate::recovery) tree: Resolved,
    pub(in crate::recovery) volume: Volume,
}

impl Manifests {
    /// What the manifests read so far name: a retained base's paths and
    /// chunks, read before anything is laid over it.
    pub(in crate::recovery) fn retained(&self) -> Retained {
        let blocks = self.volume.blocks.blocks().map(|block| RetainedBlock {
            index: block.index,
            size: block.size,
        });
        let cut = self.volume.blocks.chunk_bytes();
        Retained {
            paths: self.tree.entries().keys().cloned().collect(),
            blocks: blocks.collect(),
            block_bytes: cut.map(af_chunk_store::ChunkBytes::get),
        }
    }
}

impl Session<'_> {
    /// The tree the plan resolves to: its retained base, then every link of
    /// its chain, then its own pages, each checked against its root first;
    /// with the plan's own history objects and what the base names.
    async fn manifest(&mut self) -> Result<(Manifests, Vec<String>, Retained)> {
        let mut entries = Manifests::default();
        let mut bytes = 0_usize;
        let base = self.plan.base_page_ids.clone();
        if !base.is_empty() {
            let expected = self
                .plan
                .base_manifest_root
                .clone()
                .ok_or_else(|| error::config("checkpoint base root is absent"))?;
            let history = self
                .pages(&base, &expected, &mut entries, &mut bytes)
                .await?;
            if !history.is_empty() {
                return Err(error::config("retained base contains private history"));
            }
        }
        let retained = entries.retained();
        // The first manifest of the chain is whole: only what is laid over
        // it counts as the chain a later save weighs against writing whole.
        let over = self.plan.chain.iter().skip(1);
        let chained: usize = over.map(|link| link.page_ids.len()).sum();
        if !self.plan.chain.is_empty() {
            entries.volume.pages = chained + self.plan.page_ids.len();
        }
        for link in self.plan.chain.clone() {
            // An ancestor's history is its own generation's, never this
            // one's; each manifest of the chain is held to the page bound on
            // its own, as its commit held it.
            let _history = self
                .pages(&link.page_ids, &link.manifest_root, &mut entries, &mut 0)
                .await?;
        }
        let ids = self.plan.page_ids.clone();
        let expected = self
            .plan
            .manifest_root
            .clone()
            .ok_or_else(|| error::config("checkpoint manifest is incomplete"))?;
        let history = self
            .pages(&ids, &expected, &mut entries, &mut bytes)
            .await?;
        entries
            .tree
            .entries()
            .values()
            .try_fold(0_u64, |sum, entry| {
                sum.checked_add(match entry {
                    CheckpointEntry::File(file) => file.size,
                    CheckpointEntry::Directory { .. }
                    | CheckpointEntry::Symlink { .. }
                    | CheckpointEntry::Remove { .. } => 0,
                })
            })
            .ok_or_else(|| error::config("checkpoint expanded size overflow"))?;
        Ok((entries, history, retained))
    }

    pub(in crate::recovery) async fn pages(
        &mut self,
        ids: &[String],
        expected: &str,
        entries: &mut Manifests,
        bytes: &mut usize,
    ) -> Result<Vec<String>> {
        let checkpoint = Uuid7::parse(&self.plan.checkpoint_id)?;
        let mut digests = Vec::new();
        let mut history = Vec::new();
        let mut previous: Option<String> = None;
        let mut last_block: Option<u64> = None;
        for (position, id) in ids.iter().enumerate() {
            self.renew().await?;
            let page = self
                .plane
                .durable_task_checkpoint_page(
                    self.run,
                    &checkpoint,
                    &Uuid7::parse(id)?,
                    &CheckpointReadQuery {
                        fencing_token: self.fence,
                        pin_id: self.plan.pin.id.clone(),
                        starting_after: None,
                    },
                )
                .await?;
            garde::Validate::validate(&page)?;
            let encoded = serde_json::to_vec(&page).map_err(error::encode)?;
            *bytes = bytes
                .checked_add(encoded.len())
                .ok_or_else(|| error::config("checkpoint manifest size overflow"))?;
            if usize::try_from(page.page_number).unwrap_or(usize::MAX) != position
                || encoded.len() > CHECKPOINT_PAGE_BYTES
                || *bytes > 64 * CHECKPOINT_PAGE_BYTES
            {
                return Err(error::config(
                    "checkpoint manifest exceeds its ordered bounds",
                ));
            }
            digests.push((id.as_str(), af_core::etag::sha256_hex(&encoded)));
            for entry in page.entries {
                if previous.as_deref().is_some_and(|path| path >= entry.path()) {
                    return Err(error::config("checkpoint manifest paths are not ordered"));
                }
                previous = Some(entry.path().to_owned());
                entries.tree.apply(entry)?;
            }
            // A chain is cut one way, base and every link alike.
            if page
                .block_bytes
                .is_some_and(|bytes| !entries.volume.blocks.sized(bytes))
            {
                return Err(error::config(crate::recovery::catalog::MISCUT));
            }
            for block in page.blocks {
                // Volume order runs across a manifest's pages.
                if last_block.is_some_and(|last| last >= block.index) {
                    return Err(error::config("checkpoint manifest chunks are not ordered"));
                }
                last_block = Some(block.index);
                entries.volume.blocks.apply(block);
            }
            history.extend(page.history_objects);
            if history.len() > 256 {
                return Err(error::config("checkpoint history object bound exceeded"));
            }
        }
        if af_crypto::checkpoint_digest::manifest_root(
            digests.iter().map(|(id, digest)| (*id, digest.as_str())),
        ) != expected
        {
            return Err(error::config("checkpoint manifest root mismatch"));
        }
        Ok(history)
    }
}
