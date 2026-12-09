//! A save's manifest, built from the changes a quiesce yields: each entry listed,
//! each chunk hashed once, then only the missing chunks uploaded.
//!
//! A small file is not a chunk of its own: it is packed beside its neighbours
//! into a bundle ([`af_chunk_store::Packer`]), and the bundle is hashed and
//! registered as one object. A file names its chunk keys, or its bundle's key
//! with its slice, until registration answers each key's object.
//!
//! A quiesce that read only what changed since its parent yields a delta, which
//! [`super::lineage`] lays over the parent's tree before the save chooses
//! between writing it and writing the whole tree again.

use super::files;
use super::lineage::{Lineage, View};
use super::tree::ChangeSource;
#[cfg(test)]
use super::{
    files::Workspace,
    names::{EveryNameItsOwnFile, SecondNames},
    tree::walk,
};
use crate::{Result, error};
use af_chunk_store::{Bundle, Change, ChunkKey, Member, Packer};
use af_core::id::Uuid7;
use af_wire::durable_task::{CheckpointContent, CheckpointEntry, CheckpointPlaintext};
use futures_util::StreamExt as _;
use std::{collections::BTreeMap, sync::Arc};
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

mod pages;

/// One history chunk's key and its bytes.
pub(super) type HistoryChunk<'a> = (&'a str, Zeroizing<Vec<u8>>);

pub(super) const PLACEHOLDER: &str = "00000000-0000-7000-8000-000000000000";

/// One distinct chunk, and what is registered for it. A file chunk's bytes are
/// read again from the quiesce; history's are held in the catalog.
#[derive(Clone)]
pub(super) struct Chunk {
    pub(super) descriptor: CheckpointPlaintext,
}

impl Chunk {
    /// The chunk `descriptor` registers.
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

/// The file whose chunks the changes are on: its size, and how many of its
/// chunks were read.
#[derive(Debug)]
struct Open {
    path: String,
    size: u64,
    chunks: u64,
}

/// A finished bundle's registration, and the files it holds.
type Described = (CheckpointPlaintext, Vec<Member>);

#[derive(Debug, Default)]
pub(super) struct Catalog {
    /// Every distinct chunk the save registers.
    pub(super) chunks: BTreeMap<String, Chunk>,
    /// What the save's pages list: the whole tree, or a delta.
    pub(super) entries: BTreeMap<String, CheckpointEntry>,
    /// Where each file's bytes are, by chunk key: its own chunks, or a slice
    /// of a bundle.
    pub(super) files: BTreeMap<String, CheckpointContent>,
    /// Each chunk history splits into, in order: its key and what it registers.
    pub(super) history_chunks: Vec<(String, CheckpointPlaintext)>,
    pub(super) history: Arc<Zeroizing<Vec<u8>>>,
    /// The file whose chunks the changes are on.
    open_file: Option<Open>,
    /// The bundle the small files read so far are packed into.
    packer: Packer,
    /// The resolved tree's bytes and entries, whatever the pages list.
    pub(super) logical_bytes: u64,
    pub(super) entry_count: u32,
    /// The generation the pages are a delta against; none for a full tree.
    pub(super) parent: Option<Uuid7>,
    /// The pages every delta since the chain's full manifest wrote, this
    /// save's among them; zero for a full tree.
    pub(super) chain_pages: usize,
    /// The tree the save resolves to, for the next save to build on.
    pub(super) view: View,
}

impl Catalog {
    /// The most the save's unique new chunks upload: each uncompressed, under
    /// the encrypting cipher, with its form's byte. The daemon charges each
    /// registration that much before it knows how well the chunk compresses.
    /// Every chunk is held in memory, so the total never reaches `u64`; one
    /// that did would saturate, which no ceiling admits.
    pub(super) fn upload_bytes(&self) -> u64 {
        self.chunks.values().fold(0_u64, |sum, chunk| {
            sum.saturating_add(af_chunk_store::stored_ceiling(
                chunk.descriptor.size,
                af_wire::durable_task::CheckpointCipher::Aes256Gcm,
            ))
        })
    }

    /// A catalog of the whole tree `entries` lists, each file's chunks
    /// already hashed: what a save writes when it writes a delta's tree whole.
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
    ///
    /// # Errors
    /// A change could not be read, the changes are not a whole tree, or the
    /// pages it lays out exceed their bounds.
    pub(super) async fn read(
        source: Option<&dyn ChangeSource>,
        history: Zeroizing<Vec<u8>>,
        base: (Vec<String>, Option<&Lineage>),
        ceiling: usize,
        stop: &CancellationToken,
    ) -> Result<Self> {
        let mut catalog = Self::default();
        if let Some(source) = source {
            let mut changes = source.changes();
            while let Some(change) = changes.next().await {
                if stop.is_cancelled() {
                    return Err(error::config("checkpoint inventory cancelled"));
                }
                match change? {
                    Change::Entry(entry) => catalog.add_entry(entry)?,
                    Change::Chunk { key, bytes } if catalog.packing(&key) => {
                        if let Some(bundle) = catalog.pack(&key, &bytes)? {
                            let bundle = tokio::task::spawn_blocking(move || described(bundle));
                            catalog.add_bundle(bundle.await?);
                        }
                    }
                    Change::Chunk { key, bytes } => {
                        let descriptor =
                            tokio::task::spawn_blocking(move || descriptor(&bytes, "file")).await?;
                        catalog.add_chunk(&key, descriptor)?;
                    }
                }
            }
            catalog.close_file()?;
            if let Some(bundle) = catalog.packer.finish() {
                let bundle = tokio::task::spawn_blocking(move || described(bundle));
                catalog.add_bundle(bundle.await?);
            }
        }
        let (base_paths, lineage) = base;
        match source.and_then(ChangeSource::parent) {
            Some(parent) => {
                let lineage = lineage
                    .filter(|lineage| lineage.head() == parent)
                    .ok_or_else(|| error::config("checkpoint delta names no generation held"))?;
                catalog.close_file()?;
                catalog.rebase(lineage, history, base_paths, ceiling)
            }
            None => catalog.finish(history, base_paths, ceiling),
        }
    }

    /// The catalog of the tree `root` holds, walked in place.
    #[cfg(test)]
    pub(super) fn build(
        root: Option<&Arc<Workspace>>,
        history: Zeroizing<Vec<u8>>,
        base_paths: Vec<String>,
        stop: &CancellationToken,
    ) -> Result<Self> {
        Self::build_naming(root, history, base_paths, stop, &mut EveryNameItsOwnFile)
    }

    /// As [`Self::build`], asking `names` once per file how its name is saved.
    #[cfg(test)]
    pub(super) fn build_naming(
        root: Option<&Arc<Workspace>>,
        history: Zeroizing<Vec<u8>>,
        base_paths: Vec<String>,
        stop: &CancellationToken,
        names: &mut dyn SecondNames,
    ) -> Result<Self> {
        let mut catalog = Self::default();
        if let Some(root) = root {
            walk(root, stop, names, &mut |change| {
                match change {
                    Change::Entry(entry) => catalog.add_entry(entry)?,
                    Change::Chunk { key, bytes } if catalog.packing(&key) => {
                        if let Some(bundle) = catalog.pack(&key, &bytes)? {
                            catalog.add_bundle(described(bundle));
                        }
                    }
                    Change::Chunk { key, bytes } => {
                        catalog.add_chunk(&key, descriptor(&bytes, "file"))?;
                    }
                }
                Ok(true)
            })?;
            catalog.close_file()?;
            if let Some(bundle) = catalog.packer.finish() {
                catalog.add_bundle(described(bundle));
            }
        }
        catalog.finish(
            history,
            base_paths,
            af_wire::durable_task::CHECKPOINT_PAGE_BYTES,
        )
    }

    fn add_entry(&mut self, entry: CheckpointEntry) -> Result<()> {
        self.close_file()?;
        let path = entry.path().to_owned();
        files::valid_path(&path)?;
        if let CheckpointEntry::File(file) = &entry {
            // A packed file is placed when its bundle is finished.
            if !af_chunk_store::packs(file.size) {
                let content = CheckpointContent::Chunked {
                    objects: Vec::new(),
                };
                self.files.insert(path.clone(), content);
            }
            self.open_file = Some(Open {
                path: path.clone(),
                size: file.size,
                chunks: 0,
            });
        }
        if self.entries.insert(path, entry).is_some() {
            return Err(error::config("checkpoint path repeated"));
        }
        Ok(())
    }

    /// Counts the chunk `at` names as the next of the file being read.
    ///
    /// # Errors
    /// No file is being read at its path, or the chunk is not the next one.
    fn next_chunk(&mut self, at: &ChunkKey) -> Result<&Open> {
        let ChunkKey::File { path, index } = at;
        let open = self
            .open_file
            .as_mut()
            .filter(|open| open.path == *path)
            .ok_or_else(|| error::config("checkpoint chunk names no file being read"))?;
        if open.chunks != *index {
            return Err(error::config("checkpoint chunks arrived out of order"));
        }
        open.chunks += 1;
        Ok(open)
    }

    fn add_chunk(&mut self, at: &ChunkKey, descriptor: CheckpointPlaintext) -> Result<()> {
        let path = self.next_chunk(at)?.path.clone();
        let Some(CheckpointContent::Chunked { objects: keys }) = self.files.get_mut(&path) else {
            return Err(error::config("checkpoint chunk names a packed file"));
        };
        let key = key(&descriptor);
        keys.push(key.clone());
        self.chunks
            .entry(key)
            .or_insert_with(|| Chunk::of(descriptor));
        Ok(())
    }

    /// Whether the chunk `at` names is a file the save packs: the file being
    /// read is small and not empty.
    fn packing(&self, at: &ChunkKey) -> bool {
        let ChunkKey::File { path, .. } = at;
        self.open_file
            .as_ref()
            .is_some_and(|open| open.path == *path && af_chunk_store::packs(open.size))
    }

    /// Packs the whole of a small file, answering the bundle finished to make
    /// room for it, if one was.
    ///
    /// # Errors
    /// The chunk is not the file's first, or is not the whole file.
    fn pack(&mut self, at: &ChunkKey, bytes: &[u8]) -> Result<Option<Bundle>> {
        let open = self.next_chunk(at)?;
        if crate::byte_count(bytes.len()) != open.size {
            return Err(error::config("checkpoint file is incomplete"));
        }
        let path = open.path.clone();
        self.packer
            .add(path, bytes)
            .map_err(|_refused| error::config("checkpoint file cannot be packed"))
    }

    /// Registers a finished bundle as one object, and places each file in it.
    fn add_bundle(&mut self, (descriptor, members): Described) {
        let key = key(&descriptor);
        for member in members {
            let content = CheckpointContent::Packed {
                bundle_object_id: key.clone(),
                offset: member.offset,
                length: member.length,
            };
            self.files.insert(member.path, content);
        }
        self.chunks
            .entry(key)
            .or_insert_with(|| Chunk::of(descriptor));
    }

    /// Ends the file whose chunks were being read: it holds every chunk its
    /// size says it does.
    pub(super) fn close_file(&mut self) -> Result<()> {
        let Some(open) = self.open_file.take() else {
            return Ok(());
        };
        if open.chunks != open.size.div_ceil(files::CHUNK) {
            return Err(error::config("checkpoint file is incomplete"));
        }
        Ok(())
    }

    /// Completes a catalog of the whole tree: `history` beside it, and a
    /// removal for each of `base_paths` the tree no longer lists.
    pub(super) fn finish(
        mut self,
        history: Zeroizing<Vec<u8>>,
        base_paths: Vec<String>,
        ceiling: usize,
    ) -> Result<Self> {
        self.close_file()?;
        self.view = View::of(&self);
        self.count();
        for path in base_paths {
            if !self.entries.contains_key(&path) {
                self.entries
                    .insert(path.clone(), CheckpointEntry::Remove { path });
            }
        }
        self.add_history(history);
        // Validate the complete page layout before allocating any native plan.
        self.pages(None, ceiling)?;
        Ok(self)
    }

    /// Takes the resolved tree's bytes and entries from the view. Both are
    /// bounded by what the save holds in memory, so neither passes its type;
    /// one that did would saturate, a size the daemon's limits refuse.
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
            let descriptor = descriptor(chunk, "history");
            let key = key(&descriptor);
            self.chunks
                .entry(key.clone())
                .or_insert_with(|| Chunk::of(descriptor.clone()));
            self.history_chunks.push((key, descriptor));
        }
    }

    /// The distinct chunk the `index`th chunk of `path` is; none for a
    /// packed file, whose bytes are read as its bundle's.
    pub(super) fn file_chunk(&self, path: &str, index: u64) -> Option<&str> {
        let index = usize::try_from(index).ok()?;
        match self.files.get(path)? {
            CheckpointContent::Chunked { objects } => objects.get(index).map(String::as_str),
            CheckpointContent::Packed { .. } => None,
        }
    }

    /// Whether the save packed the file at `path` into a bundle.
    pub(super) fn packed(&self, path: &str) -> bool {
        matches!(self.files.get(path), Some(CheckpointContent::Packed { .. }))
    }
}

fn descriptor(bytes: &[u8], kind: &str) -> CheckpointPlaintext {
    CheckpointPlaintext {
        sha256: af_core::etag::sha256_hex(bytes),
        size: crate::byte_count(bytes.len()),
        kind: kind.to_owned(),
    }
}

/// A finished bundle's registration, hashed once, and the files it holds.
fn described(bundle: Bundle) -> Described {
    (descriptor(&bundle.bytes, "file"), bundle.members)
}

/// The key a bundle of `bytes` registers under: what the first read of a
/// save hashed it to, so the second read finds its object.
pub(super) fn bundle_key(bytes: &[u8]) -> String {
    key(&descriptor(bytes, "file"))
}

fn key(descriptor: &CheckpointPlaintext) -> String {
    format!(
        "{}:{}:{}",
        descriptor.kind, descriptor.sha256, descriptor.size
    )
}
