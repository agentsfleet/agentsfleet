//! Async queue for secret-scrubbed settled turns awaiting semantic fact extraction (`M269_001` §3).

pub mod sql;
pub mod worker;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_db::Db;
use jiff::Timestamp;
use sqlx::{Acquire as _, PgConnection};

use crate::backend::ScrubbedTurn;
use crate::error::{self, Result};

const CONTEXT_ENQUEUE: &str = "enqueue memory ingest job";

/// Enqueues one secret-scrubbed settled turn into `memory.ingest_jobs`.
///
/// Idempotent on `(fleet_id, turn_id)`: redelivered settles return `Ok(false)`.
///
/// # Errors
/// Reports a datastore or serialization failure.
pub(crate) async fn enqueue(
    database: &Db,
    entropy: &Entropy,
    workspace_id: &Uuid7,
    fleet_id: &Uuid7,
    turn: &ScrubbedTurn,
    now: Timestamp,
) -> Result<bool> {
    let payload_json = turn
        .to_persisted_json()
        .map_err(|source| error::Error::from(error::ErrorKind::Payload { source }))?;
    let id = entropy.uuid7(now)?;
    let mut connection = database.acquire().await?;
    let mut tx = connection
        .begin()
        .await
        .map_err(error::query(CONTEXT_ENQUEUE))?;
    let exists: Option<i32> = sqlx::query_scalar(crate::sql::LOCK_FLEET_KEY_SHARE)
        .bind(fleet_id)
        .bind(workspace_id)
        .fetch_optional(&mut *tx)
        .await
        .map_err(error::query(CONTEXT_ENQUEUE))?;
    if exists.is_none() {
        let fleet_id = fleet_id.as_str();
        let event = "memory_ingest_enqueue_fleet_deleted";
        tracing::debug!(fleet_id, event);
        tx.commit().await.map_err(error::query(CONTEXT_ENQUEUE))?;
        return Ok(false);
    }
    sqlx::query(crate::sql::ASSUME_MEMORY_ROLE)
        .execute(&mut *tx)
        .await
        .map_err(error::query(CONTEXT_ENQUEUE))?;
    let inserted = sqlx::query(sql::ENQUEUE)
        .bind(&id)
        .bind(fleet_id)
        .bind(workspace_id)
        .bind(turn.turn_id())
        .bind(&payload_json)
        .bind(jiff_sqlx::ToSqlx::to_sqlx(now))
        .execute(&mut *tx)
        .await
        .map_err(error::query(CONTEXT_ENQUEUE))?
        .rows_affected();
    tx.commit().await.map_err(error::query(CONTEXT_ENQUEUE))?;
    Ok(inserted > 0)
}

/// Tells every turn of `fleet` that settled before `before` and is not saved
/// yet that `texts` were forgotten, on the transaction that deletes them and
/// under the memory role it holds. Saved late, such a turn would bring them back.
pub(crate) async fn tell_forgotten(
    connection: &mut PgConnection,
    (workspace_id, fleet_id): (&Uuid7, &Uuid7),
    texts: &[String],
    before: Timestamp,
) -> Result<(), sqlx::Error> {
    sqlx::query(sql::TELL_FORGOTTEN)
        .bind(fleet_id)
        .bind(workspace_id)
        .bind(jiff_sqlx::ToSqlx::to_sqlx(before))
        .bind(texts)
        .execute(connection)
        .await
        .map(drop)
}
