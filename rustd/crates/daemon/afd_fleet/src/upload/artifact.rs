//! Immutable generated files, separate from the inputs rehydrated on every run.
use super::{StoredUpload, UploadRefusal, UploadRow, Uploads, row_to_stored, sniff};
use crate::{
    Error, Result,
    error::{query, rejected, stale_fence},
    run::Standing,
};
use af_core::{clock, id::Uuid7};
use af_wire::artifact::{self, Artifact, Publish};
use base64::{Engine as _, prelude::BASE64_STANDARD};
use bytes::Bytes;
use std::collections::BTreeMap;

fn unavailable() -> Error {
    Uploads::refused(UploadRefusal::StorageUnavailable, None)
}

#[derive(sqlx::FromRow)]
struct Binding {
    id: Uuid7,
    turn_id: Uuid7,
    reference: String,
    size_bytes: i64,
    sha256: String,
    available: bool,
}

impl Uploads {
    /// Reserve a fixed slot under a live run, store once, then verify the bucket copy.
    ///
    /// # Errors
    /// Refuses stale or conflicting requests, missing storage and failed verification.
    pub async fn publish(&self, run: &Standing, input: &garde::Valid<Publish>) -> Result<()> {
        let store = self.storage.as_ref().ok_or_else(unavailable)?;
        let bytes = BASE64_STANDARD
            .decode(&input.data)
            .map_err(|_invalid| rejected("Malformed generated file data"))?;
        if bytes.len() > artifact::MAX_BYTES
            || artifact::relative(&input.reference).is_none()
            || input.sha256 != af_core::etag::sha256_hex(&bytes)
        {
            return Err(rejected("Invalid generated file data"));
        }
        let media = sniff::detect_media_type(&bytes, None);
        let id = self.entropy.uuid7(clock::now())?;
        let row: UploadRow = sqlx::query_as(include_str!("sql/reserve_artifact.sql"))
            .bind(&id)
            .bind(&run.workspace_id)
            .bind(&run.fleet_id)
            .bind(&run.turn_id)
            .bind(&run.run_id)
            .bind(i64::try_from(input.fencing_token).map_err(|_invalid| stale_fence())?)
            .bind(
                i64::try_from(input.slot)
                    .map_err(|_invalid| rejected("Invalid generated file position"))?,
            )
            .bind(i64::try_from(input.call_number).map_err(|_invalid| stale_fence())?)
            .bind(&input.reference)
            .bind(&media)
            .bind(i64::try_from(bytes.len()).map_err(|_invalid| unavailable())?)
            .bind(&input.sha256)
            .bind(store.bucket_reference())
            .fetch_optional(&mut *self.database.acquire().await?)
            .await
            .map_err(query("reserve generated file"))?
            .ok_or_else(stale_fence)?;
        if row.stored_at.is_some() {
            return Ok(());
        }
        let file = row_to_stored(row)?;
        store
            .put_upload(&run.workspace_id, &file.id, Bytes::from(bytes))
            .await
            .map_err(|cause| {
                Self::refused(UploadRefusal::StorageUnavailable, Some(Box::new(cause)))
            })?;
        self.verified(&run.workspace_id, &file).await?;
        let saved = sqlx::query(include_str!("sql/confirm_artifact.sql"))
            .bind(&file.id)
            .execute(&mut *self.database.acquire().await?)
            .await
            .map_err(query("confirm generated file"))?;
        if saved.rows_affected() != 1 {
            // A delete can win and its purge can finish before the PUT.
            // Never purge a surviving reservation on a lost confirmation.
            let retained: bool =
                sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM fleet.artifacts WHERE id = $1)")
                    .bind(&file.id)
                    .fetch_one(&mut *self.database.acquire().await?)
                    .await
                    .map_err(query("check generated file reservation"))?;
            if !retained {
                self.record_orphan_purge(&run.workspace_id, &file.id, store.bucket_reference())
                    .await?;
            }
            return Err(stale_fence());
        }
        tracing::info!(event="artifact_stored", artifact_id=%file.id, run_id=%run.run_id, bytes=file.size_bytes);
        Ok(())
    }

    async fn verified(&self, workspace: &Uuid7, file: &StoredUpload) -> Result<Bytes> {
        self.storage
            .as_ref()
            .ok_or_else(unavailable)?
            .read_upload(workspace, file)
            .await
            .map_err(|cause| {
                Self::refused(UploadRefusal::StorageUnavailable, Some(Box::new(cause)))
            })?
            .map(Bytes::from)
            .ok_or_else(unavailable)
    }

    /// Batch replay the bindings for a page of settled answers.
    ///
    /// # Errors
    /// Returns a datastore error if the lookup fails.
    pub async fn artifacts(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        ids: &[Uuid7],
    ) -> Result<BTreeMap<Uuid7, Vec<Artifact>>> {
        let mut result = BTreeMap::<Uuid7, Vec<Artifact>>::new();
        if ids.is_empty() {
            return Ok(result);
        }
        let rows: Vec<Binding> = sqlx::query_as(include_str!("sql/artifacts.sql"))
            .bind(workspace)
            .bind(fleet)
            .bind(ids)
            .fetch_all(&mut *self.database.acquire().await?)
            .await
            .map_err(query("load generated files"))?;
        for row in rows {
            result.entry(row.turn_id).or_default().push(Artifact {
                id: row.id.to_string(),
                reference: row.reference,
                sha256: row.sha256,
                size_bytes: u64::try_from(row.size_bytes).map_err(|_invalid| unavailable())?,
                available: row.available,
            });
        }
        Ok(result)
    }

    /// Read the verified copy. A lost confirmation can recover only the original digest.
    ///
    /// # Errors
    /// Refuses inaccessible or corrupt storage.
    pub async fn artifact(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turn: &Uuid7,
        id: &Uuid7,
    ) -> Result<Option<(StoredUpload, Bytes)>> {
        let row: Option<UploadRow> = sqlx::query_as(include_str!("sql/read_artifact.sql"))
            .bind(workspace)
            .bind(fleet)
            .bind(turn)
            .bind(id)
            .fetch_optional(&mut *self.database.acquire().await?)
            .await
            .map_err(query("read generated file"))?;
        let Some(row) = row else { return Ok(None) };
        if self
            .storage
            .as_ref()
            .is_none_or(|store| store.bucket_reference() != row.bucket_reference)
        {
            return Err(unavailable());
        }
        let file = row_to_stored(row)?;
        let bytes = self.verified(workspace, &file).await?;
        tracing::info!(event="artifact_download", artifact_id=%id, turn_id=%turn, bytes=file.size_bytes);
        Ok(Some((file, bytes)))
    }
}
