//! The checks a create passes before its row is written.

use af_core::id::Uuid7;
use sqlx::PgConnection;

use super::{CONTEXT_WRITE, NewSchedule, Refused};
use crate::error::{self, Result};
use crate::sql;

/// Why `new` may not be created, or `None` when it may.
///
/// `fleet_verified` skips repeating [`sql::FLEET_IN_WORKSPACE`] when a keyed
/// create already checked workspace ownership earlier on this transaction.
///
/// # Errors
/// Reports a statement that failed.
pub(super) async fn refusal(
    transaction: &mut PgConnection,
    workspace: &Uuid7,
    new: &NewSchedule<'_>,
    fleet_verified: bool,
) -> Result<Option<Refused>> {
    let fleet = &new.fleet;
    if !fleet_verified {
        let in_workspace = sqlx::query(sql::FLEET_IN_WORKSPACE)
            .bind(fleet)
            .bind(workspace)
            .fetch_optional(&mut *transaction)
            .await
            .map_err(error::query(CONTEXT_WRITE))?;
        if in_workspace.is_none() {
            return Ok(Some(Refused::NoSuchFleet));
        }
    }

    // An id the store mints from the new row's own id cannot be held yet.
    let Some(key) = new.provider_schedule_id else {
        return Ok(None);
    };
    let duplicate = sqlx::query(sql::PROVIDER_SCHEDULE_ID_EXISTS)
        .bind(fleet)
        .bind(key)
        .fetch_optional(&mut *transaction)
        .await
        .map_err(error::query(CONTEXT_WRITE))?;
    Ok(duplicate.map(|_held| Refused::DuplicateKey))
}
