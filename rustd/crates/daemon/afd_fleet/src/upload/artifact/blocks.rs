//! The durable cursor advances only after a create-only PUT and verified readback.
//! No database connection or transaction is held during a bucket call.
use super::{
    Binding, Progress, Result, State, StoredUpload, UploadRefusal, Uploads, count, query, rejected,
    stale_fence, unavailable,
};
use af_core::{clock, id::Uuid7};
use af_crypto::digest::Sha256;
use af_wire::artifact::BLOCK_BYTES;
use bytes::Bytes;
use std::fmt::Write as _;

#[derive(Debug, sqlx::FromRow)]
struct Block {
    id: Uuid7,
    start_byte: i64,
    size_bytes: i64,
    sha256: String,
    bucket_reference: String,
}

/// Scoped download. Holds block metadata and fetches just one verified block at a time.
#[derive(Debug)]
pub struct ArtifactReader {
    /// Original link destination.
    pub reference: String,
    /// Full verified file length.
    pub size: usize,
    store: Uploads,
    workspace: Uuid7,
    blocks: Vec<Block>,
}

impl ArtifactReader {
    /// Read from this offset to the end of the containing block.
    ///
    /// # Errors
    /// The range, bucket, length or digest could not be verified.
    pub async fn chunk(&self, offset: usize) -> Result<Bytes> {
        let width = usize::try_from(BLOCK_BYTES).map_err(|_invalid| unavailable())?;
        let block = self.blocks.get(offset / width).ok_or_else(unavailable)?;
        let start = usize::try_from(block.start_byte).map_err(|_invalid| unavailable())?;
        let skip = offset.checked_sub(start).ok_or_else(unavailable)?;
        let data = self.store.read_block(&self.workspace, block).await?;
        if skip > data.len() || (data.is_empty() && self.size != 0) {
            return Err(unavailable());
        }
        Ok(data.slice(skip..))
    }
}

impl Uploads {
    /// Open a verified attachment for this workspace, fleet and successful answer only.
    ///
    /// # Errors
    /// The database or block index could not be read.
    pub async fn artifact(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turn: &Uuid7,
        id: &Uuid7,
    ) -> Result<Option<ArtifactReader>> {
        let row: Option<(Uuid7, String, i64)> =
            sqlx::query_as(include_str!("../sql/read_artifact.sql"))
                .bind(workspace)
                .bind(fleet)
                .bind(turn)
                .bind(id)
                .fetch_optional(&mut *self.database.acquire().await?)
                .await
                .map_err(query("read generated file"))?;
        let Some((key, reference, size)) = row else {
            return Ok(None);
        };
        let blocks = self.blocks(workspace, &key).await?;
        Ok(Some(ArtifactReader {
            reference,
            size: usize::try_from(size).map_err(|_invalid| unavailable())?,
            store: self.clone(),
            workspace: workspace.clone(),
            blocks,
        }))
    }

    async fn blocks(&self, workspace: &Uuid7, id: &Uuid7) -> Result<Vec<Block>> {
        sqlx::query_as(include_str!("../sql/artifact_blocks.sql"))
            .bind(id)
            .bind(workspace)
            .fetch_all(&mut *self.database.acquire().await?)
            .await
            .map_err(query("read generated file blocks"))
    }

    async fn read_block(&self, workspace: &Uuid7, block: &Block) -> Result<Bytes> {
        let store = self
            .storage
            .as_ref()
            .filter(|store| store.bucket_reference() == block.bucket_reference)
            .ok_or_else(unavailable)?;
        let file = StoredUpload {
            id: block.id.clone(),
            name: None,
            media_type: "application/octet-stream".to_owned(),
            size_bytes: count(block.size_bytes)?,
            sha256: block.sha256.clone(),
        };
        store
            .read_upload(workspace, &file)
            .await
            .map_err(|cause| {
                Self::refused(UploadRefusal::StorageUnavailable, Some(Box::new(cause)))
            })?
            .map(Bytes::from)
            .ok_or_else(unavailable)
    }

    async fn verify_complete(&self, file: &Binding) -> Result<()> {
        let mut digest = Sha256::new();
        let mut cursor = 0;
        // Keep readback under one normal upload's memory budget and hash in file order.
        let width = usize::try_from(crate::upload::MAX_UPLOAD_BYTES / BLOCK_BYTES).unwrap_or(1);
        let blocks = self.blocks(&file.workspace_id, &file.id).await?;
        for batch in blocks.chunks(width.max(1)) {
            let reads = batch
                .iter()
                .map(|block| self.read_block(&file.workspace_id, block));
            let verified = futures_util::future::try_join_all(reads).await?;
            for (block, bytes) in batch.iter().zip(verified) {
                if block.start_byte != cursor {
                    return Err(unavailable());
                }
                digest.update(&bytes);
                cursor += block.size_bytes;
            }
        }
        let mut hex = String::new();
        for byte in digest.finish() {
            write!(hex, "{byte:02x}").map_err(|_fmt| unavailable())?;
        }
        if cursor != file.size_bytes || hex != file.sha256 {
            return Err(rejected("Generated file digest mismatch"));
        }
        Ok(())
    }

    pub(super) async fn write_block(
        &self,
        file: &Binding,
        bytes: Bytes,
        end: u64,
    ) -> Result<Progress> {
        let store = self.storage.as_ref().ok_or_else(unavailable)?;
        let size = i64::try_from(bytes.len()).map_err(|_invalid| unavailable())?;
        let sha256 = af_core::etag::sha256_hex(&bytes);
        if file.size_bytes == size && file.sha256 != sha256 {
            return Err(rejected("Generated file digest mismatch"));
        }
        let key = if file.received_bytes == 0 {
            file.id.clone()
        } else {
            self.entropy.uuid7(clock::now())?
        };
        let bucket = store.bucket_reference();
        let id: Uuid7 = sqlx::query_scalar(include_str!("../sql/artifact_block.sql"))
            .bind(&key)
            .bind(&file.id)
            .bind(file.received_bytes)
            .bind(size)
            .bind(&sha256)
            .bind(bucket)
            .fetch_optional(&mut *self.database.acquire().await?)
            .await
            .map_err(query("reserve generated file block"))?
            .ok_or_else(stale_fence)?;
        let block = Block {
            id,
            start_byte: file.received_bytes,
            size_bytes: size,
            sha256,
            bucket_reference: bucket.to_owned(),
        };
        let result = self.save_block(file, &block, bytes, end).await;
        if result.is_err() {
            // A deletion may have purged the reserved object while PUT was in flight.
            let retained: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM fleet.artifact_blocks WHERE id=$1)",
            )
            .bind(&block.id)
            .fetch_one(&mut *self.database.acquire().await?)
            .await
            .map_err(query("retain generated block"))?;
            if !retained {
                self.record_orphan_purge(&file.workspace_id, &block.id, bucket)
                    .await?;
                return Err(stale_fence());
            }
        }
        result
    }

    async fn save_block(
        &self,
        file: &Binding,
        block: &Block,
        bytes: Bytes,
        end: u64,
    ) -> Result<Progress> {
        let store = self.storage.as_ref().ok_or_else(unavailable)?;
        store
            .put_upload(&file.workspace_id, &block.id, bytes)
            .await
            .map_err(|cause| {
                Self::refused(UploadRefusal::StorageUnavailable, Some(Box::new(cause)))
            })?;
        let complete = end == count(file.size_bytes)?;
        if complete && file.received_bytes != 0 {
            self.verify_complete(file).await?;
        } else {
            self.read_block(&file.workspace_id, block).await?;
        }
        let saved = sqlx::query(include_str!("../sql/confirm_artifact.sql"))
            .bind(&file.id)
            .bind(file.received_bytes)
            .bind(i64::try_from(end).map_err(|_invalid| unavailable())?)
            .execute(&mut *self.database.acquire().await?)
            .await
            .map_err(query("confirm generated file block"))?;
        if saved.rows_affected() != 1 {
            return Err(stale_fence());
        }
        Ok(Progress {
            received_bytes: end,
            state: if complete {
                State::Ready
            } else {
                State::Uploading
            },
        })
    }
}
