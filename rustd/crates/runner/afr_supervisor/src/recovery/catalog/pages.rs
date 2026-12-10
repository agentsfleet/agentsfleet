//! What a catalog publishes: its ordered pages, with each chunk's object in
//! place, and its history's chunks and root.

use super::{Catalog, HistoryChunk, PLACEHOLDER, files};
use crate::{Result, error};
use af_wire::durable_task::{CheckpointContent, CheckpointEntry, CheckpointPage};
use std::collections::BTreeMap;
use zeroize::Zeroizing;

impl Catalog {
    /// The history chunks, by key, with their bytes.
    pub(in crate::recovery) fn history(&self) -> impl Iterator<Item = HistoryChunk<'_>> {
        self.history_chunks
            .iter()
            .zip(self.history.chunks(files::chunk_bytes()))
            .map(|((key, _descriptor), bytes)| (key.as_str(), Zeroizing::new(bytes.to_vec())))
    }

    pub(in crate::recovery) fn history_root(
        &self,
        ids: &BTreeMap<String, String>,
    ) -> Result<String> {
        let mut history = Vec::new();
        for (key, descriptor) in &self.history_chunks {
            let id = ids
                .get(key)
                .ok_or_else(|| error::config("checkpoint history registration is incomplete"))?;
            history.push((id.as_str(), descriptor.sha256.as_str(), descriptor.size));
        }
        Ok(af_crypto::checkpoint_digest::history_root(history))
    }

    pub(in crate::recovery) fn pages(
        &self,
        ids: Option<&BTreeMap<String, String>>,
        ceiling: usize,
    ) -> Result<Vec<CheckpointPage>> {
        let mut pages = super::super::layout::Pages::new(ceiling)?;
        for (path, original) in &self.entries {
            pages.push(self.mapped_entry(path, original, ids)?)?;
        }
        let history = self
            .history_chunks
            .iter()
            .map(|(key, _descriptor)| {
                ids.map_or_else(
                    || Ok(PLACEHOLDER.to_owned()),
                    |ids| {
                        ids.get(key).cloned().ok_or_else(|| {
                            error::config("checkpoint history registration is incomplete")
                        })
                    },
                )
            })
            .collect::<Result<_>>()?;
        pages.finish(history, self.cache_trimmed)
    }

    fn mapped_entry(
        &self,
        path: &str,
        original: &CheckpointEntry,
        ids: Option<&BTreeMap<String, String>>,
    ) -> Result<CheckpointEntry> {
        let mut entry = original.clone();
        if let CheckpointEntry::File(file) = &mut entry {
            let keyed = self
                .files
                .get(path)
                .ok_or_else(|| error::config("checkpoint file mapping is absent"))?;
            // Before registration a page is laid out with a placeholder of
            // an identity's length in place of each object.
            let object = |key: &String| {
                ids.map_or_else(
                    || Ok(PLACEHOLDER.to_owned()),
                    |ids| {
                        ids.get(key).cloned().ok_or_else(|| {
                            error::config("checkpoint file registration is incomplete")
                        })
                    },
                )
            };
            file.content = match keyed {
                CheckpointContent::Chunked { objects } => CheckpointContent::Chunked {
                    objects: objects.iter().map(object).collect::<Result<_>>()?,
                },
                CheckpointContent::Packed {
                    bundle_object_id,
                    offset,
                    length,
                } => CheckpointContent::Packed {
                    bundle_object_id: object(bundle_object_id)?,
                    offset: *offset,
                    length: *length,
                },
            };
        }
        Ok(entry)
    }
}
