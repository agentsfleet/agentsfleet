//! Bounded object reads from private checkpoint storage.

use af_core::id::Uuid7;
use futures_util::StreamExt as _;
use object_store::{ObjectStoreExt as _, aws::AmazonS3, path::Path};

use super::{R2CheckpointStore, bounded, transfer::object_path};
use crate::{Result, durable_task::DurableTaskRefusal};

impl R2CheckpointStore {
    /// Verify a bounded, immutable input before releasing any of its bytes.
    pub(crate) async fn read_upload(
        &self,
        workspace: &Uuid7,
        upload: &crate::upload::StoredUpload,
    ) -> Result<Option<Vec<u8>>> {
        let session = self.session().await?;
        let path = object_path(workspace, &upload.id);
        let bytes = read_with_limit(
            &session.backend,
            &path,
            upload.size_bytes,
            crate::upload::MAX_UPLOAD_BYTES,
        )
        .await?;
        if let Some(body) = &bytes
            && af_core::etag::sha256_hex(body) != upload.sha256
        {
            return Err(DurableTaskRefusal::StorageUnavailable.into());
        }
        Ok(bytes)
    }
}

/// Reads one bounded, sealed checkpoint object through an already-opened backend.
pub(crate) async fn read_checkpoint_object_from(
    backend: &AmazonS3,
    workspace: &Uuid7,
    object: &Uuid7,
    length: u64,
) -> Result<Option<Vec<u8>>> {
    let path = object_path(workspace, object);
    bounded::operation(
        "read_checkpoint_object",
        read_bounded(backend, &path, length),
    )
    .await
}

pub(super) async fn read_bounded(
    backend: &AmazonS3,
    path: &Path,
    length: u64,
) -> Result<Option<Vec<u8>>> {
    read_with_limit(backend, path, length, af_chunk_store::MAX_OBJECT_BYTES).await
}

async fn read_with_limit(
    backend: &AmazonS3,
    path: &Path,
    length: u64,
    maximum: u64,
) -> Result<Option<Vec<u8>>> {
    if length > maximum {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    let response = match backend.get(path).await {
        Ok(response) => response,
        Err(object_store::Error::NotFound { .. }) => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    if response.meta.size != length {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    let capacity =
        usize::try_from(length).map_err(|_overflow| DurableTaskRefusal::CheckpointIncompatible)?;
    let mut stream = response.into_stream();
    let mut bytes = Vec::with_capacity(capacity);
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        if u64::try_from(bytes.len())
            .unwrap_or(u64::MAX)
            .saturating_add(u64::try_from(chunk.len()).unwrap_or(u64::MAX))
            > length
        {
            return Err(DurableTaskRefusal::CheckpointIncompatible.into());
        }
        bytes.extend_from_slice(&chunk);
    }
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) != length {
        return Err(DurableTaskRefusal::CheckpointIncompatible.into());
    }
    Ok(Some(bytes))
}
