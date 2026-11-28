//! A saved generation put in place of the volume's cache.
//!
//! ```text
//!   stage_whole(id, map, source)  every chunk fetched into a file beside the
//!                                 cache; the volume is untouched until adopted
//!   stage_lazy(id, map, source)   an empty file; chunks are fetched as read
//!   adopt(staged)                 the staged file takes the cache's name; what
//!                                 was written locally is dropped
//! ```
//!
//! A generation is staged cut the way it was saved, and adopting it cuts the
//! volume that way: a workspace keeps the chunk size of its first save on
//! every runner, whatever that runner's own setting.
//!
//! Staging changes nothing a guest can read, so a generation that cannot be
//! read whole leaves the workspace as it was. Adoption is the rewind: it
//! runs while the guest holds the disk unmounted, and the host's own cache
//! of the device is dropped before the guest mounts it again.

use std::path::Path;
use std::sync::Arc;

use af_chunk_store::{BlockMap, ChunkBytes, ChunkSource, READ_WINDOW};
use af_core::id::Uuid7;
use tokio::runtime::Handle;

use super::Volume;
use super::fetch::Remote;
use crate::cache::Cache;
use crate::chunks::Chunks;
use crate::error::{Result, held, larger};

/// A generation ready to take a volume's place.
#[derive(Debug)]
pub struct Staged {
    id: Uuid7,
    file: tempfile::NamedTempFile,
    present: Chunks,
    remote: Option<Remote>,
    /// The size the generation's chunks were saved at.
    chunk: ChunkBytes,
}

impl Volume {
    /// Stages generation `id`, every chunk `map` names fetched from `source`
    /// a window at a time and checked by it.
    ///
    /// # Errors
    /// `map` names a chunk past the volume, a chunk was refused or is not
    /// the length of its place, or the staged file would not take one. The
    /// volume is as it was.
    pub async fn stage_whole(
        &self,
        id: Uuid7,
        map: &BlockMap,
        source: &dyn ChunkSource,
    ) -> Result<Staged> {
        let (file, chunks) = self.staging(map)?;
        let cache = Cache::empty(file.reopen()?, self.bytes(), map.chunk_bytes())?;
        let named: Vec<(u64, &str)> = map.chunks().collect();
        for window in named.chunks(READ_WINDOW) {
            let objects: Vec<String> = window
                .iter()
                .map(|(_, object)| (*object).to_owned())
                .collect();
            let read = source.read_window(&objects).await?;
            for ((index, _), chunk) in window.iter().zip(read) {
                cache.put(*index, &chunk)?;
            }
        }
        cache.sync()?;
        Ok(Staged {
            id,
            file,
            present: Chunks::all(chunks),
            remote: None,
            chunk: map.chunk_bytes(),
        })
    }

    /// Stages generation `id` with nothing fetched: each chunk `map` names
    /// is read from `source` when the volume first reads it. Called on the
    /// runtime those reads then wait on.
    ///
    /// # Errors
    /// `map` names a chunk past the volume, the staged file could not be
    /// made, or no runtime runs here.
    pub fn stage_lazy(
        &self,
        id: Uuid7,
        map: BlockMap,
        source: Arc<dyn ChunkSource>,
    ) -> Result<Staged> {
        let (file, chunks) = self.staging(&map)?;
        let runtime = Handle::try_current().map_err(std::io::Error::other)?;
        let chunk = map.chunk_bytes();
        drop(Cache::empty(file.reopen()?, self.bytes(), chunk)?);
        Ok(Staged {
            id,
            file,
            chunk,
            present: Chunks::none(chunks),
            remote: Some(Remote {
                map,
                source,
                runtime,
            }),
        })
    }

    /// Puts `staged` in place of the cache: the volume is that generation,
    /// nothing is written since it, and every local write before it is gone.
    ///
    /// # Errors
    /// A quiesce is still held, or the staged file could not take the
    /// cache's name; the volume is as it was.
    pub fn adopt(&self, staged: Staged) -> Result<()> {
        let mut state = self.state();
        if state.held.is_some() {
            return Err(held());
        }
        let file = staged
            .file
            .persist(&self.path)
            .map_err(|refused| refused.error)?;
        state.cache = Cache::over(file, staged.chunk)?;
        state.written = Chunks::none(state.cache.chunks());
        state.present = staged.present;
        state.remote = staged.remote;
        state.base = Some(staged.id);
        state.epoch += 1;
        state.closed = false;
        self.closing.send_replace(false);
        Ok(())
    }

    /// An empty file beside the cache for a generation `map` names, once
    /// every chunk it names is one the volume has, cut as `map` is; and how
    /// many it then has.
    fn staging(&self, map: &BlockMap) -> Result<(tempfile::NamedTempFile, u64)> {
        let chunks = self.bytes().div_ceil(map.chunk_bytes().get());
        if let Some((index, _)) = map.chunks().find(|(index, _)| *index >= chunks) {
            return Err(larger(index, chunks));
        }
        let beside = self.path.parent().unwrap_or_else(|| Path::new("."));
        Ok((tempfile::NamedTempFile::new_in(beside)?, chunks))
    }
}
