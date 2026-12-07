//! Known request usage remains the original run's after execution stops.

use super::{Pricing, SliceColumns};
use crate::{Result, error::query};
use af_core::id::Uuid7;
use af_wire::usage::RequestUsage;
use afd_billing::biller::Settlement;
use sqlx::PgConnection;

impl Pricing {
    /// Does not advance runtime, extend ownership or accept task/model semantics.
    pub(crate) async fn original_requests(
        &self,
        connection: &mut PgConnection,
        run: &Uuid7,
        runner: &Uuid7,
        requests: &[RequestUsage],
    ) -> Result<Option<Settlement>> {
        if requests.is_empty() {
            return Ok(None);
        }
        let slice: Option<SliceColumns> =
            sqlx::query_as(include_str!("../sql/original_request_owner.sql"))
                .bind(run)
                .bind(runner)
                .fetch_optional(connection)
                .await
                .map_err(query("read original known request accounting scope"))?;
        slice
            .and_then(SliceColumns::into_slice)
            .map_or(Ok(None), |slice| self.settlement(run, slice, requests))
    }
}

impl crate::run::Runs {
    /// Financial acknowledgement for a renewal refused before extension admission.
    ///
    /// Under the run's own row lock, `FOR NO KEY UPDATE`, and no host lock.
    /// The lines are model lines numbered by the runner, so there is no
    /// number to race for, and the usage key refuses a repeat. The lock keeps
    /// the metering order, run before wallet before task, because a task's run
    /// has its runtime cursor advanced after the lines debit the wallet.
    pub(crate) async fn record_known_requests(
        &self,
        runner: &Uuid7,
        run: &Uuid7,
        pricing: &Pricing,
        requests: &[RequestUsage],
        now: jiff::Timestamp,
    ) -> Result<Option<Settlement>> {
        use sqlx::Connection as _;
        if requests.is_empty() {
            return Ok(None);
        }
        let mut connection = self.pool().acquire().await?;
        let mut tx = connection
            .begin()
            .await
            .map_err(query("begin original request accounting"))?;
        let settlement = pricing
            .original_requests(&mut tx, run, runner, requests)
            .await?;
        let outcome =
            super::log_measured(&mut tx, self.entropy(), now, settlement.as_ref(), true).await?;
        let turns = outcome.exhausted.as_ref().map(|_| self.turns());
        let stop_inserted = match (&outcome.exhausted, &turns) {
            (Some(stop), Some(turns)) => stop.stage(turns, &mut tx).await?,
            _ => false,
        };
        tx.commit()
            .await
            .map_err(query("commit original request accounting"))?;
        if let (Some(stop), Some(turns)) = (outcome.exhausted, turns) {
            stop.confirm(&turns, stop_inserted).await;
        }
        Ok(settlement)
    }
}
