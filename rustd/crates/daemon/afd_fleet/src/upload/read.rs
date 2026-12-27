//! Fleet-scoped stored upload metadata reads.

use af_core::id::Uuid7;
use sqlx::PgConnection;

use crate::Result;
use crate::error::query;

use super::{StoredUpload, UploadRow, Uploads, row_to_stored};

impl Uploads {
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
        Self::list_by_ids_on(&mut connection, workspace_id, fleet_id, ids).await
    }

    /// As [`Self::list_by_ids`], reusing a caller-held connection on the same pool.
    ///
    /// # Errors
    /// Returns a datastore error if the query cannot complete.
    pub(crate) async fn list_by_ids_on(
        connection: &mut PgConnection,
        workspace_id: &Uuid7,
        fleet_id: &Uuid7,
        ids: &[Uuid7],
    ) -> Result<Vec<StoredUpload>> {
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
        Self::list_for_fleet_on(&mut connection, workspace_id, fleet_id).await
    }

    /// As [`Self::list_for_fleet`], reusing a caller-held connection on the same pool.
    ///
    /// # Errors
    /// Returns a datastore error if the query cannot complete.
    pub(crate) async fn list_for_fleet_on(
        connection: &mut PgConnection,
        workspace_id: &Uuid7,
        fleet_id: &Uuid7,
    ) -> Result<Vec<StoredUpload>> {
        let rows: Vec<UploadRow> = sqlx::query_as(include_str!("sql/list_for_fleet.sql"))
            .bind(workspace_id)
            .bind(fleet_id)
            .fetch_all(&mut *connection)
            .await
            .map_err(query("list stored uploads for fleet"))?;
        rows.into_iter().map(row_to_stored).collect()
    }
}
