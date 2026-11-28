//! A volume's chunks in a save's manifest: each one object, listed by its
//! place in the volume.
//!
//! ```text
//!   Change::Chunk { Block { index, chunk_bytes }, bytes }
//!                                             ─► block_chunks[index] = its content's key
//!   pages                                     ─► CheckpointBlock { index, size, sha256, object }
//!                                                under the page's block_bytes, the one size
//!                                                every chunk of the save and its chain names
//!   whole save over a retained base           ─► zeros for each chunk the base names
//!                                                and the volume's map leaves out
//! ```
//!
//! A whole map leaves out a chunk that holds only zeros, and a restore lays
//! it over its base. A chunk the base names would then read as the base's
//! bytes, so the save names it as zeros: what a removal is to a base's path.

use std::collections::BTreeMap;

use af_wire::durable_task::{CheckpointBlock, CheckpointPlaintext};
use zeroize::Zeroizing;

use super::{Catalog, Chunk, PLACEHOLDER, descriptor, key};
use crate::{Result, error};

/// Why a quiesce that yields both a file and a volume's chunk is refused.
pub(super) const MIXED: &str = "checkpoint lists files and a volume's chunks";
/// Why chunks of two sizes in one save, or one chain, are refused.
pub(in crate::recovery) const MISCUT: &str = "checkpoint chunks are not all of one size";

/// One chunk a retained base names: its place in the volume and its length.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RetainedBlock {
    pub(crate) index: u64,
    pub(crate) size: u64,
}

/// What a task's retained base names, which every whole save laid over it
/// covers: a removal for a path the tree no longer lists, zeros for a chunk
/// the volume's map leaves out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Retained {
    pub(crate) paths: Vec<String>,
    pub(crate) blocks: Vec<RetainedBlock>,
    /// How long each chunk of the base's volume is, when it names any.
    pub(crate) block_bytes: Option<u64>,
}

impl From<Vec<String>> for Retained {
    /// A base saved as files names paths alone.
    fn from(paths: Vec<String>) -> Self {
        Self {
            paths,
            blocks: Vec::new(),
            block_bytes: None,
        }
    }
}

impl Catalog {
    /// Names zeros for each chunk of `base` the volume's whole map leaves
    /// out, at the size the base was cut into. A save of files lists no
    /// chunk, so it covers none.
    pub(super) fn cover(&mut self, base: &Retained) -> Result<()> {
        if !self.entries.is_empty() {
            return Ok(());
        }
        if let Some(bytes) = base.block_bytes.filter(|_| !base.blocks.is_empty()) {
            self.sized(bytes)?;
        }
        for block in &base.blocks {
            if self.block_chunks.contains_key(&block.index) {
                continue;
            }
            let made = self
                .zero_chunks
                .iter()
                .find(|(_, size)| **size == block.size);
            let key = match made.map(|(key, _)| key.clone()) {
                Some(key) => key,
                None => self.zeros_of(block.size)?,
            };
            self.block_chunks.insert(block.index, key);
        }
        Ok(())
    }

    /// Registers a chunk of `size` zeros, hashed once for every place it
    /// covers; its key.
    fn zeros_of(&mut self, size: u64) -> Result<String> {
        let zeros = Zeroizing::new(vec![0; length(size)?]);
        let descriptor = descriptor(&zeros, "file");
        let key = key(&descriptor);
        self.chunks
            .entry(key.clone())
            .or_insert_with(|| Chunk::file(descriptor));
        self.zero_chunks.insert(key.clone(), size);
        Ok(key)
    }

    /// Each chunk of zeros the save itself made, by its key, with its bytes.
    pub(in crate::recovery) fn zeros(
        &self,
    ) -> impl Iterator<Item = Result<(&str, Zeroizing<Vec<u8>>)>> {
        self.zero_chunks
            .iter()
            .map(|(key, size)| Ok((key.as_str(), Zeroizing::new(vec![0; length(*size)?]))))
    }

    /// Holds the save to chunks of `bytes`: the size the first named.
    pub(super) fn sized(&mut self, bytes: u64) -> Result<()> {
        if *self.block_bytes.get_or_insert(bytes) == bytes {
            Ok(())
        } else {
            Err(error::config(MISCUT))
        }
    }

    /// Lists the chunk at `index` of a volume cut into chunks of
    /// `chunk_bytes` as the content `descriptor` names. A volume's chunks
    /// come alone, each once and all of one size.
    pub(super) fn add_block(
        &mut self,
        (index, chunk_bytes): (u64, u64),
        descriptor: CheckpointPlaintext,
    ) -> Result<()> {
        if !self.entries.is_empty() {
            return Err(error::config(MIXED));
        }
        self.sized(chunk_bytes)?;
        let key = key(&descriptor);
        if self.block_chunks.insert(index, key.clone()).is_some() {
            return Err(error::config("checkpoint chunk repeated"));
        }
        self.chunks
            .entry(key)
            .or_insert_with(|| Chunk::file(descriptor));
        Ok(())
    }

    /// The key of the content the chunk at `index` holds.
    pub(in crate::recovery) fn block_chunk(&self, index: u64) -> Option<&str> {
        self.block_chunks.get(&index).map(String::as_str)
    }

    /// The manifest's blocks in volume order, each naming its registered
    /// object from `ids`, or a placeholder while the layout alone is sized.
    pub(super) fn blocks(
        &self,
        ids: Option<&BTreeMap<String, String>>,
    ) -> Result<Vec<CheckpointBlock>> {
        let listed = self.block_chunks.iter().map(|(index, key)| {
            let chunk = self.chunks.get(key);
            let chunk = chunk.ok_or_else(|| error::config("checkpoint chunk mapping is absent"))?;
            let object = match ids {
                None => PLACEHOLDER.to_owned(),
                Some(ids) => ids
                    .get(key)
                    .cloned()
                    .ok_or_else(|| error::config("checkpoint chunk registration is incomplete"))?,
            };
            Ok(CheckpointBlock {
                index: *index,
                size: chunk.descriptor.size,
                sha256: chunk.descriptor.sha256.clone(),
                object,
            })
        });
        listed.collect()
    }
}

/// A chunk's length as this host counts memory.
fn length(size: u64) -> Result<usize> {
    usize::try_from(size)
        .map_err(|source| error::boundary("checkpoint chunk size overflow", source))
}
