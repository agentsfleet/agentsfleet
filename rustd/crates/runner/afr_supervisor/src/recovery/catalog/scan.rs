//! Streaming change-source scan into required and build-cache packers.

use af_chunk_store::{Bundle, Change, ChunkKey};
use af_wire::durable_task::{
    CHECKPOINT_FILE_KIND, CheckpointContent, CheckpointEntry, CheckpointPlaintext, CheckpointTier,
};
use futures_util::StreamExt as _;
use tokio_util::sync::CancellationToken;
use zeroize::Zeroizing;

use super::{Catalog, Chunk, Open, described, descriptor, key};
use crate::{
    Result, error,
    recovery::{build_cache::BuildCachePolicy, files, links, tree::ChangeSource},
};

impl Catalog {
    pub(super) async fn scan_source(
        &mut self,
        source: &dyn ChangeSource,
        build_cache: Option<&BuildCachePolicy<'_>>,
        stop: &CancellationToken,
    ) -> Result<()> {
        let mut changes = source.changes();
        while let Some(change) = changes.next().await {
            if stop.is_cancelled() {
                return Err(error::config("checkpoint inventory cancelled"));
            }
            match change? {
                Change::Entry(entry) => {
                    if af_guest_wire::uploads::is_uploads_relative_path(entry.path()) {
                        self.close_file()?;
                        continue;
                    }
                    self.add_entry(entry, build_cache)?;
                }
                Change::Chunk { key, bytes } => {
                    let ChunkKey::File { path, .. } = &key;
                    if af_guest_wire::uploads::is_uploads_relative_path(path) {
                        continue;
                    }
                    self.ingest_chunk(key, bytes).await?;
                }
            }
        }
        self.close_file()?;
        self.flush_packers().await
    }

    async fn ingest_chunk(&mut self, key: ChunkKey, bytes: Zeroizing<Vec<u8>>) -> Result<()> {
        let tier = self.open_tier(&key)?;
        if tier.is_build_cache() && self.cache_overflowed {
            self.next_chunk(&key)?;
            return Ok(());
        }
        if self.packing(&key) {
            if let Some(bundle) = self.pack(&key, &bytes, tier)? {
                let kind = tier.object_kind();
                let bundle = tokio::task::spawn_blocking(move || described(bundle, kind));
                self.add_bundle(tier, bundle.await?);
            }
            return Ok(());
        }
        let kind = tier.object_kind();
        let desc = tokio::task::spawn_blocking(move || descriptor(&bytes, kind)).await?;
        self.add_chunk(&key, desc)
    }

    async fn flush_packers(&mut self) -> Result<()> {
        if let Some(bundle) = self.required_packer.finish() {
            let bundle =
                tokio::task::spawn_blocking(move || described(bundle, CHECKPOINT_FILE_KIND));
            self.add_bundle(CheckpointTier::Required, bundle.await?);
        }
        if !self.cache_overflowed
            && let Some(bundle) = self.cache_packer.finish()
        {
            let kind = CheckpointTier::BuildCache.object_kind();
            let bundle = tokio::task::spawn_blocking(move || described(bundle, kind));
            self.add_bundle(CheckpointTier::BuildCache, bundle.await?);
        }
        Ok(())
    }

    fn open_tier(&self, at: &ChunkKey) -> Result<CheckpointTier> {
        let ChunkKey::File { path, .. } = at;
        self.open_file
            .as_ref()
            .filter(|open| open.path == *path)
            .map(|open| open.tier)
            .ok_or_else(|| error::config("checkpoint chunk names no file being read"))
    }

    pub(super) fn add_entry(
        &mut self,
        mut entry: CheckpointEntry,
        build_cache: Option<&BuildCachePolicy<'_>>,
    ) -> Result<()> {
        self.close_file()?;
        let path = entry.path().to_owned();
        files::valid_path(&path)?;
        if let CheckpointEntry::Symlink { target, .. } = &mut entry {
            links::relativize(&path, target)?;
        }
        if let CheckpointEntry::File(file) = &mut entry {
            if let Some(policy) = build_cache
                && policy.file_cache_root(&file.path).is_some()
            {
                file.tier = CheckpointTier::BuildCache;
                self.seen_cache_entries = self.seen_cache_entries.saturating_add(1);
                self.seen_cache_bytes = self.seen_cache_bytes.saturating_add(file.size);
                let caps = policy.settings.caps();
                let max_entries =
                    usize::try_from(caps.effective_max_entries()).unwrap_or(usize::MAX);
                if self.seen_cache_entries > max_entries
                    || self.seen_cache_bytes > caps.effective_max_bytes()
                {
                    self.cache_overflowed = true;
                }
            }
            if !af_chunk_store::packs(file.size) {
                self.files.insert(
                    path.clone(),
                    CheckpointContent::Chunked {
                        objects: Vec::new(),
                    },
                );
            }
            self.open_file = Some(Open {
                path: path.clone(),
                size: file.size,
                tier: file.tier,
                chunks: 0,
            });
        }
        if self.entries.insert(path, entry).is_some() {
            return Err(error::config("checkpoint path repeated"));
        }
        Ok(())
    }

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

    pub(super) fn add_chunk(&mut self, at: &ChunkKey, desc: CheckpointPlaintext) -> Result<()> {
        let path = self.next_chunk(at)?.path.clone();
        self.add_repacked_chunk(&path, desc)
    }

    pub(super) fn add_repacked_chunk(
        &mut self,
        path: &str,
        desc: CheckpointPlaintext,
    ) -> Result<()> {
        let Some(CheckpointContent::Chunked { objects: keys }) = self.files.get_mut(path) else {
            return Err(error::config("checkpoint chunk names a packed file"));
        };
        let key = key(&desc);
        keys.push(key.clone());
        self.chunks.entry(key).or_insert_with(|| Chunk::of(desc));
        Ok(())
    }

    pub(super) fn packing(&self, at: &ChunkKey) -> bool {
        let ChunkKey::File { path, .. } = at;
        self.open_file
            .as_ref()
            .is_some_and(|open| open.path == *path && af_chunk_store::packs(open.size))
    }

    pub(super) fn pack(
        &mut self,
        at: &ChunkKey,
        bytes: &[u8],
        tier: CheckpointTier,
    ) -> Result<Option<Bundle>> {
        let open = self.next_chunk(at)?;
        if crate::byte_count(bytes.len()) != open.size {
            return Err(error::config("checkpoint file is incomplete"));
        }
        let path = open.path.clone();
        let packer = match tier {
            CheckpointTier::Required => &mut self.required_packer,
            CheckpointTier::BuildCache => &mut self.cache_packer,
        };
        packer
            .add(path, bytes)
            .map_err(|_refused| error::config("checkpoint file cannot be packed"))
    }

    pub(super) fn add_bundle(&mut self, tier: CheckpointTier, (desc, members): super::Described) {
        let key = key(&desc);
        let count = u32::try_from(members.len()).unwrap_or(u32::MAX);
        self.bundle_files.push((tier, count));
        for member in members {
            let content = CheckpointContent::Packed {
                bundle_object_id: key.clone(),
                offset: member.offset,
                length: member.length,
            };
            self.files.insert(member.path, content);
        }
        self.chunks.entry(key).or_insert_with(|| Chunk::of(desc));
    }

    pub(super) fn close_file(&mut self) -> Result<()> {
        let Some(open) = self.open_file.take() else {
            return Ok(());
        };
        if open.chunks != open.size.div_ceil(files::CHUNK) {
            return Err(error::config("checkpoint file is incomplete"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    #![expect(clippy::expect_used, reason = "test asserts scan succeeds")]
    use super::*;
    use futures_util::stream::BoxStream;

    struct FakeUploadsSource;
    impl ChangeSource for FakeUploadsSource {
        fn changes(&self) -> BoxStream<'_, Result<Change>> {
            let entry = CheckpointEntry::Directory {
                path: ".agentsfleet/uploads/u1".to_owned(),
            };
            let chunk = Change::Chunk {
                key: ChunkKey::File {
                    path: ".agentsfleet/uploads/u1/doc.pdf".to_owned(),
                    index: 0,
                },
                bytes: Zeroizing::new(b"%PDF".to_vec()),
            };
            Box::pin(futures_util::stream::iter([
                Ok(Change::Entry(entry)),
                Ok(chunk),
            ]))
        }
    }

    #[tokio::test]
    async fn scan_source_skips_uploads_entries_and_chunks() {
        let stop = CancellationToken::new();
        let mut catalog = Catalog::default();
        catalog
            .scan_source(&FakeUploadsSource, None, &stop)
            .await
            .expect("scan succeeds");
        assert!(catalog.entries.is_empty());
    }
}
