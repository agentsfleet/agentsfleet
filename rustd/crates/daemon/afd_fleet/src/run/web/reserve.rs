//! Lock the fleet's policy, the current thread holder and the live run in
//! parent-first order in one statement (`M265_002` T9). Commit (and release every
//! lock) before any HTTP send.

use af_core::id::Uuid7;
use af_fleet_runtime::config::HttpEgress;
use sqlx::{Acquire as _, PgConnection};

use super::{Failure, VendorName, failure::reservation};
use crate::error::{Result, run_cancelled, run_not_found, stale_fence};
use crate::run::{
    Runs,
    sql::{FLEET_STATUS_ACTIVE, RUN_STATUS_ACTIVE},
    standing::LiveRun,
};

/// One row from [`sql/authorize.sql`].
#[derive(sqlx::FromRow)]
struct AuthorizedRow {
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    turn_id: Uuid7,
    fence: i64,
    live_seq: i64,
    actor: String,
    fleet_status: String,
    http_egress: String,
    thread_row_id: Uuid7,
    run_live: bool,
    thread_holds: bool,
}

pub(super) struct Claim<'a> {
    pub(super) runner: &'a Uuid7,
    pub(super) run: &'a Uuid7,
    pub(super) fence: u64,
    /// The call's one-based number within its run.
    pub(super) call_number: u64,
    /// The call as every run of the turn asks it ([`crate::run::effect::asked`]).
    pub(super) call: String,
}

impl Claim<'_> {
    pub(super) async fn authorize(
        &self,
        runs: &Runs,
        dispatch: Option<(VendorName, &'static str)>,
        deadline: tokio::time::Instant,
    ) -> Result<LiveRun> {
        tokio::time::timeout_at(deadline, self.commit(runs, dispatch))
            .await
            .map_err(super::failure::deadline)?
    }

    async fn commit(
        &self,
        runs: &Runs,
        dispatch: Option<(VendorName, &'static str)>,
    ) -> Result<LiveRun> {
        let mut connection = runs.pool().acquire().await.map_err(reservation)?;
        let Some((vendor, operation)) = dispatch else {
            // Read-only check runs in one autocommit statement (6 -> 1 RT).
            let (owner, _thread_row) = self.prove(&mut connection).await?;
            return Ok(owner);
        };
        let mut tx = connection.begin().await.map_err(reservation)?;
        let (owner, thread_row) = self.prove(&mut tx).await?;
        sqlx::query(include_str!("sql/reserve.sql"))
            .bind(self.run)
            .bind(self.number())
            .bind(vendor.name())
            .bind(operation)
            .bind(self.key(&owner.turn_id, operation))
            .execute(&mut *tx)
            .await
            .map_err(reservation)?;
        // A competing upsert may have held the counter lock past expiry.
        let still_live: bool = sqlx::query_scalar(include_str!("sql/holds_post_reserve.sql"))
            .bind(self.run)
            .bind(self.runner)
            .bind(RUN_STATUS_ACTIVE)
            .bind(&thread_row)
            .bind(owner.fence)
            .fetch_one(&mut *tx)
            .await
            .map_err(reservation)?;
        if !still_live {
            let _rolled_back = tx.rollback().await;
            return Err(stale_fence());
        }
        tx.commit().await.map_err(reservation)?;
        #[cfg(any(test, feature = "test-util"))]
        if let Some(committed) = &runs.web.post_commit {
            drop(connection);
            committed.notify_one();
            std::future::pending::<()>().await;
        }
        Ok(owner)
    }

    async fn prove(&self, connection: &mut PgConnection) -> Result<(LiveRun, Uuid7)> {
        let row: AuthorizedRow = sqlx::query_as(include_str!("sql/authorize.sql"))
            .bind(self.run)
            .bind(self.runner)
            .bind(RUN_STATUS_ACTIVE)
            .fetch_optional(connection)
            .await
            .map_err(reservation)?
            .ok_or_else(run_not_found)?;
        if !row.run_live {
            return Err(run_not_found());
        }
        let owner = LiveRun {
            lane_id: row.thread_row_id.clone(),
            tenant_id: row.workspace_id.clone(),
            model: String::new(),
            fleet_id: row.fleet_id,
            workspace_id: row.workspace_id,
            turn_id: row.turn_id,
            fence: row.fence,
            live_seq: row.live_seq,
            actor: row.actor,
        };
        if !row.thread_holds || !owner.holds(self.fence) {
            return Err(stale_fence());
        }
        if row.fleet_status != FLEET_STATUS_ACTIVE {
            return Err(run_cancelled());
        }
        if row.http_egress != HttpEgress::Public.as_str() {
            return Err(Failure::Restricted.into());
        }
        Ok((owner, row.thread_row_id))
    }
}
