//! Sealed physical upload batch for checkpoint objects.

use super::{
    Object,
    transfer::Transfers,
    uploads::{BATCH_BYTES, CONCURRENT_PUTS, ciphertext_size},
};
use crate::{Result, error};
use af_core::id::Uuid7;
use af_wire::durable_task::{CHECKPOINT_BATCH, CheckpointObjectStatus, CheckpointUpload};
use futures_util::{StreamExt as _, TryStreamExt as _, stream};
use std::collections::{BTreeMap, HashMap};
use zeroize::Zeroizing;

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
        let mut sends = Vec::with_capacity(objects.len());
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
            Ok::<String, crate::Error>(object.object_id.clone())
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
