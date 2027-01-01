//! Authenticated streaming decryption of packed and multi-chunk checkpoint files.

use std::collections::BTreeMap;
use std::pin::Pin;
use std::sync::Arc;

use af_core::id::Uuid7;
use af_wire::durable_task::{CheckpointContent, CheckpointObject};
use bytes::Bytes;
use futures_util::{Stream, StreamExt as _, stream};
use object_store::aws::AmazonS3;

use crate::{
    Result,
    durable_task::{
        DurableTaskRefusal,
        storage::{R2CheckpointStore, read_checkpoint_object_from},
    },
};

/// Verified streaming reader for one ordinary file stored in a durable task's
/// committed checkpoint.
pub struct CheckpointFileReader {
    /// Workspace-relative file path.
    pub path: String,
    /// Full verified logical byte length.
    pub size: usize,
    workspace_id: Uuid7,
    content: CheckpointContent,
    objects: BTreeMap<String, SealedObject>,
    storage: R2CheckpointStore,
}

/// Wraps one `CheckpointObject` so its `data_key` is zeroized on drop.
#[derive(Clone)]
pub(super) struct SealedObject(pub(super) CheckpointObject);

impl Drop for SealedObject {
    fn drop(&mut self) {
        use zeroize::Zeroize as _;
        if let Some(key) = self.0.data_key.as_mut() {
            key.zeroize();
        }
    }
}

impl std::fmt::Debug for CheckpointFileReader {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CheckpointFileReader")
            .field("path", &self.path)
            .field("size", &self.size)
            .finish_non_exhaustive()
    }
}

impl CheckpointFileReader {
    pub(super) const fn new(
        path: String,
        size: usize,
        workspace_id: Uuid7,
        content: CheckpointContent,
        objects: BTreeMap<String, SealedObject>,
        storage: R2CheckpointStore,
    ) -> Self {
        Self {
            path,
            size,
            workspace_id,
            content,
            objects,
            storage,
        }
    }

    /// Streams the verified plaintext byte range `[start, end)` from R2,
    /// authenticating the first chunk before returning so storage or cipher
    /// errors fail before HTTP success headers are written.
    ///
    /// # Errors
    /// Invalid byte range, missing object in storage, or failed AEAD/digest
    /// verification.
    pub async fn stream(
        self,
        start: usize,
        end: usize,
    ) -> Result<Pin<Box<dyn Stream<Item = Result<Bytes>> + Send>>> {
        if start > end || end > self.size {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
        if start == end {
            return Ok(Box::pin(stream::empty()));
        }
        let Self {
            workspace_id,
            content,
            mut objects,
            storage,
            ..
        } = self;
        let backend = storage.backend().await?;
        match content {
            CheckpointContent::Packed {
                bundle_object_id,
                offset,
                length,
            } => {
                let object = objects
                    .remove(&bundle_object_id)
                    .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
                let bundle = open_object(&backend, &workspace_id, object).await?;
                let slice = slice_packed(bundle.expose(), offset, length, start, end)?;
                Ok(Box::pin(stream::once(async move { Ok(slice) })))
            }
            CheckpointContent::Chunked { objects: order } => {
                stream_chunked(backend, workspace_id, &order, &objects, start, end).await
            }
        }
    }
}

// not a limit: concurrency pace for ordered chunk reads; remaining chunks follow
const STREAM_PREFETCH: usize = 4;

async fn stream_chunked(
    backend: AmazonS3,
    workspace_id: Uuid7,
    order: &[String],
    objects: &BTreeMap<String, SealedObject>,
    start: usize,
    end: usize,
) -> Result<Pin<Box<dyn Stream<Item = Result<Bytes>> + Send>>> {
    let slices = plan_chunk_slices(order, objects, start, end)?;
    let mut iter = slices.into_iter();
    let first = iter
        .next()
        .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
    let backend = Arc::new(backend);
    let workspace_id = Arc::new(workspace_id);
    let head = read_chunk_slice(&backend, &workspace_id, first).await?;
    let tail = stream::iter(iter)
        .map(move |slice| {
            let backend = Arc::clone(&backend);
            let workspace_id = Arc::clone(&workspace_id);
            async move {
                read_chunk_slice(&backend, &workspace_id, slice)
                    .await
                    .inspect_err(|error| {
                        tracing::warn!(
                            event = "checkpoint_file_stream_chunk_failed",
                            error_code = error.code().as_str(),
                            "chunk verification failed mid-stream"
                        );
                    })
            }
        })
        .buffered(STREAM_PREFETCH);
    Ok(Box::pin(stream::once(async move { Ok(head) }).chain(tail)))
}

pub(super) struct ChunkSlice {
    pub(super) object: SealedObject,
    pub(super) start: usize,
    pub(super) end: usize,
}

pub(super) fn slice_packed(
    bundle: &[u8],
    offset: u32,
    length: u32,
    start: usize,
    end: usize,
) -> Result<Bytes> {
    let base =
        usize::try_from(offset).map_err(|_invalid| DurableTaskRefusal::CheckpointIncompatible)?;
    let len =
        usize::try_from(length).map_err(|_invalid| DurableTaskRefusal::CheckpointIncompatible)?;
    let file_end = base
        .checked_add(len)
        .filter(|&file_end| file_end <= bundle.len())
        .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
    let file_bytes = bundle
        .get(base..file_end)
        .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
    let slice = file_bytes
        .get(start..end)
        .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
    Ok(Bytes::copy_from_slice(slice))
}

pub(super) fn plan_chunk_slices(
    order: &[String],
    objects: &BTreeMap<String, SealedObject>,
    start: usize,
    end: usize,
) -> Result<Vec<ChunkSlice>> {
    let mut cursor = 0_usize;
    let mut slices = Vec::new();
    for id in order {
        let object = objects
            .get(id)
            .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
        let chunk_len = usize::try_from(object.0.plaintext.size)
            .map_err(|_invalid| DurableTaskRefusal::CheckpointIncompatible)?;
        let chunk_end = cursor
            .checked_add(chunk_len)
            .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
        if chunk_end > start && cursor < end {
            slices.push(ChunkSlice {
                object: object.clone(),
                start: start.saturating_sub(cursor),
                end: end.min(chunk_end).saturating_sub(cursor),
            });
        }
        cursor = chunk_end;
    }
    if slices.is_empty() {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    Ok(slices)
}

async fn read_chunk_slice(
    backend: &AmazonS3,
    workspace_id: &Uuid7,
    slice: ChunkSlice,
) -> Result<Bytes> {
    let opened = open_object(backend, workspace_id, slice.object).await?;
    let part = opened
        .expose()
        .get(slice.start..slice.end)
        .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
    Ok(Bytes::copy_from_slice(part))
}

async fn open_object(
    backend: &AmazonS3,
    workspace_id: &Uuid7,
    mut object: SealedObject,
) -> Result<af_crypto::secret::SecretBytes> {
    let id = Uuid7::parse(&object.0.object_id)
        .map_err(|_invalid| DurableTaskRefusal::CheckpointIncompatible)?;
    let length = af_chunk_store::stored_length(&object.0)
        .map_err(|_invalid| DurableTaskRefusal::CheckpointIncompatible)?;
    let ciphertext = read_checkpoint_object_from(backend, workspace_id, &id, length)
        .await?
        .ok_or(DurableTaskRefusal::CheckpointIncompatible)?;
    let workspace = workspace_id.clone();
    tokio::task::spawn_blocking(move || af_chunk_store::open(&workspace, &mut object.0, ciphertext))
        .await
        .map_err(|_invalid| DurableTaskRefusal::CheckpointIncompatible)?
        .map_err(|_invalid| DurableTaskRefusal::CheckpointIncompatible.into())
}
