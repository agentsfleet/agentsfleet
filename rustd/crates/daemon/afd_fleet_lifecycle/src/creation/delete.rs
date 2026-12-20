//! Deleting a fleet: its live runs are marked cancelled and the row goes, in
//! one transaction under one lock and one tag check, so a refused or failed
//! delete changes nothing.
//!
//! [`Creations::hold_delete`] locks the row and checks the tag first so a
//! concurrent fleet change waits rather than staling the tag before the purge.
//! Schedules (`fleet.schedules`) and timers (`loops.timers`) cascade cleanly
//! when the fleet row is deleted inside [`Creations::delete`].

use af_core::id::Uuid7;
use afd_turns::view::activity;
use sqlx::{PgConnection, Postgres, Transaction};

use super::{CONTEXT, Creations, etag, read};
use crate::{
    Access, Result,
    error::{ErrorKind, query},
    person,
};
use read::Stored;

/// A fleet's delete between its tag check and its purge: the fleet's row held
/// `FOR UPDATE` on one open transaction.
///
/// Dropped, it rolls back and changes nothing.
#[derive(Debug)]
#[must_use = "a held delete either purges or rolls back"]
pub struct HeldDelete {
    transaction: Transaction<'static, Postgres>,
    workspace: Uuid7,
    fleet: Uuid7,
}

impl HeldDelete {
    /// The transaction the fleet's row is held on, for the writes that must
    /// land under the same lock.
    pub fn connection(&mut self) -> &mut PgConnection {
        &mut self.transaction
    }
}

impl Creations {
    /// Locks `fleet` for its delete and refuses a caller who is not a current
    /// member, a fleet outside the workspace, and a stale tag `expected`.
    ///
    /// The lock is the one a fleet change and a schedule insert wait on, so
    /// the tag checked here is the tag the purge deletes under.
    ///
    /// # Errors
    /// Those refusals, and datastore failures.
    pub async fn hold_delete(
        &self,
        access: Access<'_>,
        fleet: &Uuid7,
        expected: &str,
    ) -> Result<HeldDelete> {
        let connection = self.database.acquire().await?;
        let mut transaction = Transaction::begin(connection, None)
            .await
            .map_err(query(CONTEXT))?;
        person::current(&mut transaction, access).await?;
        let row = read::lock(&mut transaction, access.workspace, fleet).await?;
        tagged(fleet, &row, expected)?;
        Ok(HeldDelete {
            transaction,
            workspace: access.workspace.clone(),
            fleet: fleet.clone(),
        })
    }

    /// Ends the held fleet's live runs and deletes it, then commits.
    ///
    /// Runners hear their Cancel only after the commit, so no runner stops for
    /// a delete that rolled back; the workspace's open walls hear after it too.
    ///
    /// # Errors
    /// Datastore failures; any error rolls back the whole delete.
    pub async fn delete(&self, held: HeldDelete) -> Result<()> {
        let HeldDelete {
            mut transaction,
            workspace,
            fleet,
        } = held;
        sqlx::query(crate::sql::LOCK_FLEET_THREADS)
            .bind(&fleet)
            .bind(&workspace)
            .execute(&mut *transaction)
            .await
            .map_err(query(CONTEXT))?;
        let cancelled = super::cancel_runs(&mut transaction, &workspace, &fleet).await?;
        crate::purge::delete_after_thread_lock(&mut transaction, &workspace, &fleet).await?;
        transaction.commit().await.map_err(query(CONTEXT))?;
        let streams = self.turns.streams();
        activity::fleets_changed(&streams, &workspace).await;
        let subject = afd_bus::Subject::CheckpointMaintenanceWake;
        let outcome = streams.publish(&subject, "").await;
        afd_bus::observe_notification(&subject, outcome);
        self.announce_cancellations(cancelled).await;
        Ok(())
    }
}

/// Refuses a tag that is not `row`'s current one.
fn tagged(fleet: &Uuid7, row: &Stored, expected: &str) -> Result<()> {
    let current = etag(fleet, row.resource_version);
    if expected != current {
        return Err(ErrorKind::Stale { etag: current }.into());
    }
    Ok(())
}
