//! Register distinct chunks, then seal and PUT missing ones in bounded batches.
//! File chunks re-read from the quiesce; small files repack per tier (`required`
//! vs `build_cache`) so bytes that changed between reads never upload.

use super::{
    Object,
    busy::{self, BusyBudget},
    catalog::{self, Catalog},
    transfer::Transfers,
    tree::ChangeSource,
};
use crate::{Result, error};
use af_chunk_store::{Bundle, Change, ChunkKey, Packer};
use af_core::id::Uuid7;
use af_wire::durable_task::{
    CHECKPOINT_BATCH, CHECKPOINT_BUILD_CACHE_KIND, CHECKPOINT_FILE_KIND, CheckpointObjectStatus,
    CheckpointPlaintext, CheckpointTier, CheckpointUpload,
};
use futures_util::{StreamExt as _, TryStreamExt as _, stream};
use std::collections::{BTreeMap, HashMap};
use zeroize::Zeroizing;

const CONCURRENT_PUTS: usize = 4;
pub(super) const BATCH_BYTES: u64 = CONCURRENT_PUTS as u64 * af_chunk_store::MAX_OBJECT_BYTES;

/// The most `object` can store as, before its chunk is compressed and sealed.
pub(super) fn ciphertext_size(object: &af_wire::durable_task::CheckpointObject) -> u64 {
    af_chunk_store::stored_ceiling(object.plaintext.size, object.cipher)
}

/// Logs how one owner's publication ended: the generation it committed, or
/// the failure that left the previous generation current.
pub(super) fn logged<T>(
    owner_kind: &'static str,
    started: tokio::time::Instant,
    published: &Result<T>,
    generation: impl FnOnce(&T) -> u64,
) {
    match published {
        Ok(committed) => {
            let generation = generation(committed);
            let publish_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
            tracing::info!(
                event = "checkpoint_published",
                owner_kind,
                generation,
                publish_ms
            );
        }
        // The run says once that no storage is configured; this is no outage.
        Err(failure) if failure.code() == af_core::error_code::RUN_CHECKPOINT_UNCONFIGURED => {}
        Err(failure) => {
            let error_code = failure.code();
            tracing::warn!(event = "checkpoint_publication_failed", owner_kind, %error_code);
        }
    }
}

/// The daemon end of one save: register plaintext, then upload a sealed batch.
pub(super) trait Publisher {
    /// Registers `descriptors`, answering one object for each, in order.
    async fn register(&mut self, descriptors: Vec<CheckpointPlaintext>) -> Result<Vec<Object>>;

    /// Told each registered batch, out of `total` distinct chunks.
    async fn registered(&mut self, objects: &[Object], total: usize);

    /// Seals and PUTs `pending`; the objects whose PUT was accepted.
    async fn upload_batch(
        &mut self,
        pending: Vec<(Object, Zeroizing<Vec<u8>>)>,
    ) -> Result<Vec<String>>;

    /// Existing custody bounds for waiting out another live writer on a busy
    /// object; `None` fails busy immediately without retrying.
    fn busy_budget(&self) -> Option<BusyBudget<'_>> {
        None
    }
}

/// What a save registered and uploaded.
pub(super) struct Published {
    /// Each distinct chunk's object.
    pub(super) ids: BTreeMap<String, String>,
    /// The objects whose PUT the bucket accepted.
    pub(super) uploaded: Vec<String>,
}

/// Registers every chunk of `catalog`, then uploads missing history and file chunks.
pub(super) async fn publish(
    publisher: &mut impl Publisher,
    catalog: &Catalog,
    source: Option<&dyn ChangeSource>,
) -> Result<Published> {
    let started = tokio::time::Instant::now();
    let (ids, mut missing) = busy::register(publisher, catalog).await?;
    let register_ms = millis(started.elapsed());
    let to_upload = missing.len();
    let mut pending = Pending::default();
    for (key, bytes) in catalog.history() {
        if let Some(object) = missing.remove(key) {
            pending.push(publisher, object, bytes).await?;
        }
    }
    if !missing.is_empty() {
        let source = source.ok_or_else(|| error::config("checkpoint file has no workspace"))?;
        let mut changes = source.changes();
        let (mut req_packer, mut req_bundle) = (Packer::default(), None::<&str>);
        let (mut cache_packer, mut cache_bundle) = (Packer::default(), None::<&str>);
        while !missing.is_empty()
            && let Some(change) = changes.next().await
        {
            let Change::Chunk {
                key: ChunkKey::File { path, index },
                bytes,
            } = change?
            else {
                continue;
            };
            if let Some((tier, bundle_id)) = catalog.packed_entry(&path) {
                if !missing.contains_key(bundle_id) {
                    continue;
                }
                let (packer, active) = match tier {
                    CheckpointTier::Required => (&mut req_packer, &mut req_bundle),
                    CheckpointTier::BuildCache => (&mut cache_packer, &mut cache_bundle),
                };
                let kind = tier.object_kind();
                if active.is_some_and(|cur| cur != bundle_id)
                    && let Some(bundle) = packer.finish()
                {
                    pending
                        .bundle(publisher, &mut missing, bundle, kind)
                        .await?;
                }
                *active = Some(bundle_id);
                if let Some(bundle) = packer
                    .add(path, &bytes)
                    .map_err(|_refused| error::config("checkpoint file cannot be packed"))?
                {
                    pending
                        .bundle(publisher, &mut missing, bundle, kind)
                        .await?;
                }
                continue;
            }
            if let Some(object) = catalog
                .file_chunk(&path, index)
                .and_then(|key| missing.remove(key))
            {
                pending.push(publisher, object, bytes).await?;
            }
        }
        for (mut packer, kind) in [
            (req_packer, CHECKPOINT_FILE_KIND),
            (cache_packer, CHECKPOINT_BUILD_CACHE_KIND),
        ] {
            if !missing.is_empty()
                && let Some(bundle) = packer.finish()
            {
                pending
                    .bundle(publisher, &mut missing, bundle, kind)
                    .await?;
            }
        }
    }
    if !missing.is_empty() {
        return Err(error::config("checkpoint chunk vanished before its upload"));
    }
    pending.flush(publisher).await?;
    // Where a save's time goes, so its cost is measured before it is tuned.
    tracing::info!(
        event = "checkpoint_upload_measured",
        objects = ids.len(),
        reused = ids.len().saturating_sub(to_upload),
        uploaded = pending.uploaded.len(),
        uploaded_ceiling_bytes = pending.ceiling_bytes,
        batches = pending.batches,
        concurrent_puts = CONCURRENT_PUTS,
        register_ms,
        put_ms = millis(pending.put),
        total_ms = millis(started.elapsed()),
    );
    Ok(Published {
        ids,
        uploaded: pending.uploaded,
    })
}

pub(super) fn millis(elapsed: std::time::Duration) -> u64 {
    u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
}

/// Each distinct chunk's object, and the objects still missing their bytes.
pub(super) type Registered = (BTreeMap<String, String>, BTreeMap<String, Object>);

/// Chunks waiting to be sealed and PUT together, and what was accepted.
#[derive(Default)]
pub(super) struct Pending {
    batch: Vec<(Object, Zeroizing<Vec<u8>>)>,
    bytes: u64,
    uploaded: Vec<String>,
    /// The batches' stored-size ceilings, batch count, and PUT time.
    ceiling_bytes: u64,
    batches: u64,
    put: std::time::Duration,
}

impl Pending {
    pub(super) async fn push(
        &mut self,
        publisher: &mut impl Publisher,
        object: Object,
        bytes: Zeroizing<Vec<u8>>,
    ) -> Result<()> {
        let size = ciphertext_size(&object);
        if !self.batch.is_empty()
            && (self.bytes + size > BATCH_BYTES || self.batch.len() >= CHECKPOINT_BATCH)
        {
            self.flush(publisher).await?;
        }
        self.batch.push((object, bytes));
        self.bytes += size;
        Ok(())
    }

    /// Queues `bundle` when its key is still missing.
    async fn bundle(
        &mut self,
        publisher: &mut impl Publisher,
        missing: &mut BTreeMap<String, Object>,
        bundle: Bundle,
        kind: &'static str,
    ) -> Result<()> {
        let bytes = bundle.bytes;
        let (key, bytes) =
            tokio::task::spawn_blocking(move || (catalog::bundle_key(&bytes, kind), bytes)).await?;
        if let Some(object) = missing.remove(&key) {
            self.push(publisher, object, bytes).await?;
        }
        Ok(())
    }

    pub(super) async fn flush(&mut self, publisher: &mut impl Publisher) -> Result<()> {
        if self.batch.is_empty() {
            return Ok(());
        }
        self.ceiling_bytes = self.ceiling_bytes.saturating_add(self.bytes);
        self.batches += 1;
        self.bytes = 0;
        let started = tokio::time::Instant::now();
        let accepted = publisher
            .upload_batch(std::mem::take(&mut self.batch))
            .await?;
        self.put += started.elapsed();
        self.uploaded.extend(accepted);
        Ok(())
    }
}

pub(super) struct UploadBatch {
    pub(super) descriptors: Vec<CheckpointUpload>,
    bytes: BTreeMap<String, Vec<u8>>,
}

impl UploadBatch {
    pub(super) fn seal(
        workspace: &Uuid7,
        pending: Vec<(Object, Zeroizing<Vec<u8>>)>,
    ) -> Result<Self> {
        let bytes = pending.iter().fold(0_u64, |sum, (object, _)| {
            sum.saturating_add(ciphertext_size(object))
        });
        if pending.is_empty() || pending.len() > CHECKPOINT_BATCH || bytes > BATCH_BYTES {
            return Err(error::config("checkpoint physical batch exceeds its bound"));
        }
        let mut ciphertexts = BTreeMap::new();
        let mut descriptors = Vec::with_capacity(pending.len());
        for (mut object, plaintext) in pending {
            if !matches!(object.status, CheckpointObjectStatus::Missing) {
                return Err(error::config(
                    "checkpoint physical batch has no upload owner",
                ));
            }
            let bytes = af_chunk_store::seal(workspace, &mut object, plaintext)?;
            descriptors.push(CheckpointUpload {
                object_id: object.object_id.clone(),
                ciphertext_sha256: af_core::etag::sha256_hex(&bytes),
                ciphertext_length: crate::byte_count(bytes.len()),
            });
            if ciphertexts
                .insert(object.object_id.clone(), bytes)
                .is_some()
            {
                return Err(error::config("checkpoint upload identity repeated"));
            }
        }
        Ok(Self {
            descriptors,
            bytes: ciphertexts,
        })
    }

    /// PUTs each sealed chunk through the daemon's signed link, four at once.
    pub(super) async fn put(
        &mut self,
        objects: Vec<af_wire::durable_task::CheckpointObject>,
        namespace: &str,
        transfers: &Transfers,
    ) -> Result<Vec<String>> {
        let objects: Vec<_> = objects.into_iter().map(Object::from).collect();
        if objects.len() != self.descriptors.len() {
            return Err(error::config("checkpoint upload batch is incomplete"));
        }
        let by_id: HashMap<&str, &CheckpointUpload> = self
            .descriptors
            .iter()
            .map(|descriptor| (descriptor.object_id.as_str(), descriptor))
            .collect();
        let mut sends = Vec::new();
        for object in objects {
            let descriptor = by_id
                .get(object.object_id.as_str())
                .copied()
                .ok_or_else(|| error::config("checkpoint upload names another object"))?;
            if !matches_descriptor(&object, descriptor, namespace) {
                return Err(error::config("checkpoint ciphertext authorization differs"));
            }
            let bytes = self
                .bytes
                .remove(&object.object_id)
                .ok_or_else(|| error::config("checkpoint upload identity repeated"))?;
            if !matches!(object.status, CheckpointObjectStatus::Reused) {
                sends.push((object, bytes));
            }
        }
        stream::iter(sends.into_iter().map(async move |(object, bytes)| {
            let transfer = object
                .transfer
                .as_ref()
                .ok_or_else(|| error::config("checkpoint upload transfer is absent"))?;
            transfers.upload(transfer, bytes).await?;
            Ok(object.object_id.clone())
        }))
        .buffer_unordered(CONCURRENT_PUTS)
        .try_collect()
        .await
    }
}

fn matches_descriptor(object: &Object, descriptor: &CheckpointUpload, namespace: &str) -> bool {
    object.object_id == descriptor.object_id
        && object.repository == namespace
        && object.ciphertext_sha256.as_deref() == Some(descriptor.ciphertext_sha256.as_str())
        && object.ciphertext_length == Some(descriptor.ciphertext_length)
}
