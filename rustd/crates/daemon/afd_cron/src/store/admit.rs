//! The checks a create passes before its row is written.

use af_core::id::Uuid7;
use sqlx::PgConnection;

use super::{CONTEXT_WRITE, NewSchedule, Refused};
use crate::error::{self, Result};
use crate::sql;

/// Why `new` may not be created, or `None` when it may.
///
/// Checks workspace ownership and optional duplicate upstream id in a single
/// statement (`M265_002` S12).
///
/// # Errors
/// Reports a statement that failed.
pub(super) async fn refusal(
    transaction: &mut PgConnection,
    workspace: &Uuid7,
    new: &NewSchedule<'_>,
) -> Result<Option<Refused>> {
    let (owned, duplicate): (bool, bool) = sqlx::query_as(sql::PROVIDER_SCHEDULE_ID_EXISTS)
        .bind(new.fleet)
        .bind(workspace)
        .bind(new.provider_schedule_id)
        .fetch_one(&mut *transaction)
        .await
        .map_err(error::query(CONTEXT_WRITE))?;
    if !owned {
        return Ok(Some(Refused::NoSuchFleet));
    }
    Ok(duplicate.then_some(Refused::DuplicateKey))
}
