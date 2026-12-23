//! The journal belongs to the file. Never hold a DB connection during storage I/O.
use super::{
    Binding, Error, Progress, Result, State, UploadRefusal, Uploads, count, query, rejected,
    stale_fence, unavailable,
};
use crate::durable_task::storage::Object;
use af_crypto::digest::Sha256;
use af_wire::artifact::part_bytes;
use bytes::Bytes;
use futures_util::TryStreamExt as _;

pub(super) fn storage(cause: impl Into<Error>) -> Error {
    Uploads::refused(
        UploadRefusal::StorageUnavailable,
        Some(Box::new(cause.into())),
    )
}

impl Uploads {
    pub(super) async fn append(
        &self,
        file: &Binding,
        current: Progress,
        offset: u64,
        data: Bytes,
    ) -> Result<Progress> {
        let size = count(file.size_bytes)?;
        let width = part_bytes(size);
        let length = u64::try_from(data.len()).map_err(|_invalid| unavailable())?;
        if offset > current.received_bytes
            || !offset.is_multiple_of(width)
            || (size != 0 && offset >= size)
            || length != (size - offset).min(width)
        {
            return Err(rejected("Invalid generated file part"));
        }
        let index = i32::try_from(offset / width).map_err(|_invalid| unavailable())?;
        let digest = af_core::etag::sha256_hex(&data);
        if size == length && file.sha256 != digest {
            return Err(rejected("Generated file digest mismatch"));
        }
        if offset < current.received_bytes || current.state == State::Ready {
            let matches: Option<bool> =
                sqlx::query_scalar("SELECT part_sha256[$2] = $3 FROM fleet.artifacts WHERE id=$1")
                    .bind(&file.id)
                    .bind(index + 1)
                    .bind(&digest)
                    .fetch_optional(&mut *self.database.acquire().await?)
                    .await
                    .map_err(query("check generated file replay"))?;
            return if matches == Some(true) {
                Ok(current)
            } else {
                Err(rejected("Generated file replay mismatch"))
            };
        }

        self.store_artifact_part(file, index, digest, offset + length, data)
            .await
    }

    async fn store_artifact_part(
        &self,
        file: &Binding,
        index: i32,
        digest: String,
        end: u64,
        data: Bytes,
    ) -> Result<Progress> {
        let size = count(file.size_bytes)?;
        let store = self
            .storage
            .as_ref()
            .filter(|store| {
                file.bucket_reference
                    .as_deref()
                    .is_none_or(|b| b == store.bucket_reference())
            })
            .ok_or_else(unavailable)?;
        let bucket = store.bucket_reference();
        let session = store.session().await.map_err(storage)?;
        let object = session.object(&file.workspace_id, &file.id);
        let mut upload = file.multipart_id.clone();
        if size > part_bytes(size) && upload.is_none() {
            upload = Some(
                session
                    .begin_upload(&file.workspace_id, &file.id)
                    .await
                    .map_err(storage)?,
            );
        }

        let reservation =
            sqlx::query_scalar::<_, Vec<String>>(include_str!("../sql/reserve_part.sql"))
                .bind(&file.id)
                .bind(file.received_bytes)
                .bind(&upload)
                .bind(bucket)
                .bind(index + 1)
                .bind(digest)
                .bind(end == size)
                .bind(&file.multipart_id)
                .fetch_optional(&mut *self.database.acquire().await?)
                .await
                .map_err(query("bind generated file part"))?;
        let Some(etags) = reservation else {
            if file.multipart_id.is_none()
                && let Some(id) = &upload
            {
                object.abort(id).await.map_err(storage)?;
            }
            return Err(stale_fence());
        };

        if file.bucket_reference.is_none()
            && let Some(bus) = &self.bus
        {
            crate::durable_task::checkpoint::wake_maintenance(bus).await;
        }
        let result = async {
            let receipt = if let Some(id) = &upload {
                let part = usize::try_from(index).map_err(|_invalid| unavailable())?;
                let uploaded = object
                    .part(id, part, data, (end == size).then_some(etags))
                    .await;
                self.receipt(file, &object, id, end == size, uploaded)
                    .await?
            } else {
                let confirmed = session
                    .put_artifact(&file.workspace_id, &file.id, &file.sha256, data)
                    .await
                    .map_err(storage)?;
                if !confirmed && !verify(file, &object).await? {
                    return Err(unavailable());
                }
                None
            };
            self.confirm_artifact(file, end, upload.as_deref(), receipt)
                .await
        }
        .await;
        if result.is_err() && end == size {
            // A deletion can be acknowledged before an in-flight PUT/Complete returns.
            let retained: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM fleet.artifacts WHERE id=$1 AND bucket_reference IS NOT NULL)",
            )
            .bind(&file.id)
            .fetch_one(&mut *self.database.acquire().await?)
            .await
            .map_err(query("retain generated file"))?;
            if !retained {
                self.record_orphan_purge(&file.workspace_id, &file.id, bucket)
                    .await?;
                return Err(stale_fence());
            }
        }
        result
    }

    async fn confirm_artifact(
        &self,
        file: &Binding,
        end: u64,
        upload: Option<&str>,
        receipt: Option<String>,
    ) -> Result<Progress> {
        let saved = sqlx::query(include_str!("../sql/confirm_artifact.sql"))
            .bind(&file.id)
            .bind(file.received_bytes)
            .bind(i64::try_from(end).map_err(|_invalid| unavailable())?)
            .bind(upload)
            .bind(receipt)
            .execute(&mut *self.database.acquire().await?)
            .await
            .map_err(query("commit generated file progress"))?;
        if saved.rows_affected() != 1 {
            return Err(stale_fence());
        }
        Ok(Progress {
            received_bytes: end,
            state: if end == count(file.size_bytes)? {
                State::Ready
            } else {
                State::Uploading
            },
        })
    }

    async fn receipt(
        &self,
        file: &Binding,
        object: &Object<'_>,
        upload: &str,
        last: bool,
        result: object_store::Result<Option<String>>,
    ) -> Result<Option<String>> {
        if let Ok(Some(etag)) = result {
            return Ok(Some(etag));
        }
        // Complete may have succeeded even if its response or the DB commit was lost.
        if last && verify(file, object).await? {
            return Ok(None);
        }
        if matches!(result, Err(object_store::Error::NotFound { .. })) {
            // R2 expires abandoned sessions. Restart from the sealed runner copy.
            sqlx::query(include_str!("../sql/restart_artifact.sql"))
                .bind(&file.id)
                .bind(upload)
                .bind(file.received_bytes)
                .execute(&mut *self.database.acquire().await?)
                .await
                .map_err(query("restart expired multipart upload"))?;
            return Err(stale_fence());
        }
        Err(result.err().map_or_else(unavailable, storage))
    }
}

async fn verify(file: &Binding, object: &Object<'_>) -> Result<bool> {
    let size = count(file.size_bytes)?;
    let Some(result) = object.read(size, 0..size).await.map_err(storage)? else {
        return Ok(false);
    };
    let mut digest = Sha256::new();
    let mut stream = result.into_stream();
    let mut length = 0;
    while let Some(chunk) = stream.try_next().await.map_err(storage)? {
        length += u64::try_from(chunk.len()).map_err(|_invalid| unavailable())?;
        digest.update(&chunk);
    }
    if length != size || hex::encode(digest.finish()) != file.sha256 {
        return Err(rejected("Generated file digest mismatch"));
    }
    Ok(true)
}
