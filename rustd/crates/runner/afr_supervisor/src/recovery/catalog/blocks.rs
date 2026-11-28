//! A volume's chunks in a save's manifest: each one object, listed by its
//! place in the volume.
//!
//! ```text
//!   Change::Chunk { Block { index }, bytes }  ─► block_chunks[index] = its content's key
//!   pages                                     ─► CheckpointBlock { index, size, sha256, object }
//! ```

use std::collections::BTreeMap;

use af_wire::durable_task::{CheckpointBlock, CheckpointPlaintext};

use super::{Catalog, Chunk, PLACEHOLDER, key};
use crate::{Result, error};

/// Why a quiesce that yields both a file and a volume's chunk is refused.
pub(super) const MIXED: &str = "checkpoint lists files and a volume's chunks";

impl Catalog {
    /// Lists the chunk at `index` of the volume as the content `descriptor`
    /// names. A volume's chunks come alone and each once.
    pub(super) fn add_block(&mut self, index: u64, descriptor: CheckpointPlaintext) -> Result<()> {
        if !self.entries.is_empty() {
            return Err(error::config(MIXED));
        }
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
