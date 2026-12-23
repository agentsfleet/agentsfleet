//! Durable upload reservation, create-only bucket writes, replay arbitration,
//! and fleet-scoped metadata queries.

use std::time::Instant;

use af_core::{clock, id::Uuid7};
use afd_db::constraint::violates_foreign_key;
use bytes::Bytes;
use sqlx::Connection as _;

use crate::Result;
use crate::durable_task::storage::R2CheckpointStore;
use crate::error::query;
use crate::run::turn_checkpoint::{RECEIPT_REPLAY, Receipt};

use super::sniff::{detect_media_type, within_upload_ceiling};
use super::{
    EVENT_STORED, StoreUploadInput, StoredUpload, UploadConflictKind, UploadRefusal, UploadRow,
    Uploads, log_refused, row_to_stored, upload_receipt_scope, upload_request_digest,
};

const FK_UPLOADS_FLEET_WORKSPACE: &str = "fk_uploads_fleet_workspace";

enum Reserved {
    AlreadyStored(StoredUpload),
    PendingWrite(StoredUpload, String),
}

impl Uploads {
    /// Reserves, uploads create-only to R2 (SSE-S3), and marks one file part stored.
    ///
    /// # Errors
    /// Returns `503 UZ-AGT-028` when bucket storage is unconfigured or fails,
    /// `413 UZ-REQ-002` when over 20 MiB, `409 UZ-AGT-016` / `UZ-FLEET-004` on
    /// replay digest mismatch, or `404 UZ-AGT-009` if the fleet does not exist
    /// or was deleted mid-write.
    pub async fn store_part(&self, input: StoreUploadInput) -> Result<StoredUpload> {
        let started = Instant::now();
        if !within_upload_ceiling(input.bytes.len()) {
            log_refused(
                &input.workspace_id,
                &input.fleet_id,
                None,
                UploadRefusal::TooLarge,
            );
            return Err(Self::refused(UploadRefusal::TooLarge, None));
        }
        let Some(store) = self.storage.as_ref() else {
            let reason = UploadRefusal::StorageUnavailable;
            log_refused(&input.workspace_id, &input.fleet_id, None, reason);
            return Err(Self::refused(reason, None));
        };
        let sha256 = af_core::etag::sha256_hex(&input.bytes);
        let media_type = detect_media_type(&input.bytes, input.declared_media_type.as_deref());
        let (upload, bucket_ref) = match self
            .reserve_row(&input, &sha256, &media_type, store.bucket_reference())
            .await?
        {
            Reserved::AlreadyStored(stored) => return Ok(stored),
            Reserved::PendingWrite(pending, bucket_ref) => (pending, bucket_ref),
        };
        let StoreUploadInput {
            workspace_id,
            fleet_id,
            bytes,
            ..
        } = input;
        self.write_and_mark(
            store,
            &workspace_id,
            &fleet_id,
            Bytes::from(bytes),
            upload,
            &bucket_ref,
            started,
        )
        .await
    }

    /// Loads stored uploads belonging to `(workspace_id, fleet_id)` matching `ids`.
    ///
    /// # Errors
    /// Returns a datastore error if the query cannot complete.
    pub async fn list_by_ids(
        &self,
        workspace_id: &Uuid7,
        fleet_id: &Uuid7,
        ids: &[Uuid7],
    ) -> Result<Vec<StoredUpload>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut connection = self.database.acquire().await?;
        let rows: Vec<UploadRow> = sqlx::query_as(include_str!("sql/list_by_ids.sql"))
            .bind(workspace_id)
            .bind(fleet_id)
            .bind(ids)
            .bind(true)
            .fetch_all(&mut *connection)
            .await
            .map_err(query("list stored uploads by id"))?;
        rows.into_iter().map(row_to_stored).collect()
    }

    /// Verify the upload belongs to this visible chat turn before reading its bytes.
    ///
    /// # Errors
    /// Refuses unavailable storage, corrupt bytes and database failures.
    pub async fn download(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turn: &Uuid7,
        id: &Uuid7,
    ) -> Result<Option<(StoredUpload, Bytes)>> {
        let row: Option<UploadRow> = sqlx::query_as(include_str!("sql/download.sql"))
            .bind(workspace)
            .bind(fleet)
            .bind(turn)
            .bind(id)
            .bind(afd_turns::Producer::Steer.as_str())
            .bind(af_wire::turn::TurnKind::Chat.as_str())
            .fetch_optional(&mut *self.database.acquire().await?)
            .await
            .map_err(query("find a stored upload on its chat turn"))?;
        let Some(row) = row else {
            return Ok(None);
        };
        let unavailable = || Self::refused(UploadRefusal::StorageUnavailable, None);
        let store = self
            .storage
            .as_ref()
            .filter(|store| store.bucket_reference() == row.bucket_reference)
            .ok_or_else(unavailable)?;
        let upload = row_to_stored(row)?;
        let bytes = store
            .read_upload(workspace, &upload)
            .await
            .map_err(|error| {
                Self::refused(UploadRefusal::StorageUnavailable, Some(Box::new(error)))
            })?
            .ok_or_else(unavailable)?;
        Ok(Some((upload, Bytes::from(bytes))))
    }

    /// Loads every stored upload belonging to `(workspace_id, fleet_id)`, in upload order.
    ///
    /// Used on checkpointed continuation runs so a fresh sandbox re-places earlier
    /// uploads that were excluded from checkpoint tar streams.
    ///
    /// # Errors
    /// Returns a datastore error if the query cannot complete.
    pub async fn list_for_fleet(
        &self,
        workspace_id: &Uuid7,
        fleet_id: &Uuid7,
    ) -> Result<Vec<StoredUpload>> {
        let mut connection = self.database.acquire().await?;
        let rows: Vec<UploadRow> = sqlx::query_as(include_str!("sql/list_for_fleet.sql"))
            .bind(workspace_id)
            .bind(fleet_id)
            .fetch_all(&mut *connection)
            .await
            .map_err(query("list stored uploads for fleet"))?;
        rows.into_iter().map(row_to_stored).collect()
    }

    async fn reserve_row(
        &self,
        input: &StoreUploadInput,
        sha256: &str,
        media_type: &str,
        bucket_reference: &str,
    ) -> Result<Reserved> {
        let scope = upload_receipt_scope(&input.workspace_id, &input.fleet_id, input.part_index);
        let digest = upload_request_digest(sha256, input.name.as_deref());
        let candidate_id = self.entropy.uuid7(clock::now())?;
        let size_bytes = i64::try_from(input.bytes.len())
            .map_err(|_overflow| Self::refused(UploadRefusal::TooLarge, None))?;

        let mut connection = self.database.acquire().await?;
        let mut tx = connection
            .begin()
            .await
            .map_err(query("begin upload reservation transaction"))?;
        let inserted = sqlx::query_scalar::<_, Uuid7>(include_str!("sql/reserve.sql"))
            .bind(&scope)
            .bind(&input.operation_id)
            .bind(&digest)
            .bind(&candidate_id)
            .bind(&input.workspace_id)
            .bind(&input.fleet_id)
            .bind(input.name.as_deref())
            .bind(media_type)
            .bind(size_bytes)
            .bind(sha256)
            .bind(bucket_reference)
            .fetch_optional(&mut *tx)
            .await;
        match inserted {
            Ok(Some(id)) => {
                tx.commit()
                    .await
                    .map_err(query("commit upload reservation"))?;
                let size = u64::try_from(size_bytes).unwrap_or(0);
                let stored = StoredUpload {
                    id,
                    name: input.name.clone(),
                    media_type: media_type.to_owned(),
                    size_bytes: size,
                    sha256: sha256.to_owned(),
                };
                Ok(Reserved::PendingWrite(stored, bucket_reference.to_owned()))
            }
            Ok(None) => {
                let existing = resolve_replay(&mut tx, input, &scope, &digest).await;
                if let Err(rollback_err) = tx.rollback().await {
                    let event = "upload_replay_rollback_failed";
                    tracing::warn!(event, reason = %rollback_err);
                }
                existing
            }
            Err(error) if violates_foreign_key(&error, FK_UPLOADS_FLEET_WORKSPACE) => {
                let reason = UploadRefusal::FleetNotFound;
                log_refused(&input.workspace_id, &input.fleet_id, None, reason);
                Err(Self::refused(reason, None))
            }
            Err(error) => Err(query("reserve upload row and replay receipt")(error)),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "passing owned payload bytes avoids cloning a 20 MiB upload buffer"
    )]
    async fn write_and_mark(
        &self,
        store: &R2CheckpointStore,
        workspace_id: &Uuid7,
        fleet_id: &Uuid7,
        payload: Bytes,
        upload: StoredUpload,
        bucket_reference: &str,
        started: Instant,
    ) -> Result<StoredUpload> {
        if let Err(error) = store.put_upload(workspace_id, &upload.id, payload).await {
            let reason = UploadRefusal::StorageUnavailable;
            log_refused(workspace_id, fleet_id, Some(&upload.id), reason);
            return Err(Self::refused(reason, Some(Box::new(error))));
        }
        if !self.mark_stored(workspace_id, fleet_id, &upload.id).await? {
            self.record_orphan_purge(workspace_id, &upload.id, bucket_reference)
                .await?;
            let reason = UploadRefusal::FleetNotFound;
            log_refused(workspace_id, fleet_id, Some(&upload.id), reason);
            return Err(Self::refused(reason, None));
        }
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let (event, workspace_id, fleet_id, upload_id, media_type, size_bytes) = (
            EVENT_STORED,
            workspace_id.as_str(),
            fleet_id.as_str(),
            upload.id.as_str(),
            upload.media_type.as_str(),
            upload.size_bytes,
        );
        tracing::info!(
            event,
            workspace_id,
            fleet_id,
            upload_id,
            media_type,
            size_bytes,
            duration_ms
        ); // log-id-allowed: operator upload audit event (no file name or bytes)
        Ok(upload)
    }

    async fn mark_stored(
        &self,
        workspace_id: &Uuid7,
        fleet_id: &Uuid7,
        upload_id: &Uuid7,
    ) -> Result<bool> {
        let mut connection = self.database.acquire().await?;
        let marked: Option<Uuid7> = sqlx::query_scalar(include_str!("sql/mark_stored.sql"))
            .bind(upload_id)
            .bind(workspace_id)
            .bind(fleet_id)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query("mark upload row stored"))?;
        Ok(marked.is_some())
    }

    pub(super) async fn record_orphan_purge(
        &self,
        workspace_id: &Uuid7,
        upload_id: &Uuid7,
        bucket_reference: &str,
    ) -> Result<()> {
        let mut connection = self.database.acquire().await?;
        sqlx::query(include_str!("sql/record_purge.sql"))
            .bind(upload_id)
            .bind(workspace_id)
            .bind(bucket_reference)
            .execute(&mut *connection)
            .await
            .map_err(query(
                "record orphan upload purge after mid-write fleet delete",
            ))?;
        if let Some(bus) = self.bus.as_ref() {
            crate::durable_task::checkpoint::wake_maintenance(bus).await;
        }
        Ok(())
    }
}

async fn resolve_replay(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    input: &StoreUploadInput,
    scope: &str,
    digest: &str,
) -> Result<Reserved> {
    let receipt: Receipt = sqlx::query_as(RECEIPT_REPLAY)
        .bind(scope)
        .bind(&input.operation_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(query("read upload replay receipt"))?
        .ok_or_else(|| Uploads::refused(UploadRefusal::StorageUnavailable, None))?;
    if receipt.request_digest != digest {
        let reason = match input.conflict_kind {
            UploadConflictKind::Message => UploadRefusal::MessageReplayConflict,
            UploadConflictKind::Create => UploadRefusal::CreateReplayConflict,
        };
        log_refused(
            &input.workspace_id,
            &input.fleet_id,
            Some(&receipt.resource_id),
            reason,
        );
        return Err(Uploads::refused(reason, None));
    }
    let ids = [receipt.resource_id];
    let row: Option<UploadRow> = sqlx::query_as(include_str!("sql/list_by_ids.sql"))
        .bind(&input.workspace_id)
        .bind(&input.fleet_id)
        .bind(&ids[..])
        .bind(false)
        .fetch_optional(&mut **tx)
        .await
        .map_err(query("load replayed upload row"))?;
    let Some(row) = row else {
        let reason = UploadRefusal::FleetNotFound;
        log_refused(&input.workspace_id, &input.fleet_id, Some(&ids[0]), reason);
        return Err(Uploads::refused(reason, None));
    };
    let is_stored = row.stored_at.is_some();
    let bucket_reference = row.bucket_reference.clone();
    let stored = row_to_stored(row)?;
    if is_stored {
        Ok(Reserved::AlreadyStored(stored))
    } else {
        Ok(Reserved::PendingWrite(stored, bucket_reference))
    }
}
