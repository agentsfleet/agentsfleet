//! Known request usage remains the original run's after execution stops.

use super::{Pricing, SliceColumns};
use crate::{Result, error::query, run::sql};
use af_core::id::Uuid7;
use af_wire::usage::{LineKind, RequestUsage};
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
    /// Financial acknowledgement for a report or mid-run usage frame without
    /// advancing runtime or modifying `thread.runs`.
    ///
    /// Under the run's own row lock, `FOR NO KEY UPDATE`, and no host lock.
    /// The lines are model lines numbered by the runner, so there is no
    /// number to race for, and the usage key refuses a repeat.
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
        let (outcome, _spent) =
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

    /// Records mid-run model request lines idempotently and answers the highest
    /// recorded model sequence together with whether any durable task allowance
    /// still permits execution. When `subagent_lane_id` is present, rolls newly
    /// spent `model_nanos` into any owning root durable task inside the same
    /// transaction.
    pub(crate) async fn record_usage_lines(
        &self,
        runner: &Uuid7,
        run: &Uuid7,
        pricing: &Pricing,
        requests: &[RequestUsage],
        subagent_lane_id: Option<&Uuid7>,
        now: jiff::Timestamp,
    ) -> Result<(Option<u32>, bool, afd_billing::Nanos)> {
        use sqlx::Connection as _;
        let mut connection = self.pool().acquire().await?;
        let mut tx = connection
            .begin()
            .await
            .map_err(query("begin mid-run usage report"))?;
        let settlement = pricing
            .original_requests(&mut tx, run, runner, requests)
            .await?;
        let (outcome, spent) =
            super::log_measured(&mut tx, self.entropy(), now, settlement.as_ref(), true).await?;
        if let Some(lane_id) = subagent_lane_id
            && spent.as_i64() > 0
        {
            self.rollup_subagent_midrun_usage_on(&mut tx, lane_id, spent)
                .await?;
        }
        let max_seq: Option<i64> = sqlx::query_scalar(sql::renew::SELECT_RECORDED_THROUGH)
            .bind(run)
            .bind(LineKind::Model.as_str())
            .fetch_one(&mut *tx)
            .await
            .map_err(query("read highest recorded usage sequence"))?;
        let turns = outcome.exhausted.as_ref().map(|_| self.turns());
        let stop_inserted = match (&outcome.exhausted, &turns) {
            (Some(stop), Some(turns)) => stop.stage(turns, &mut tx).await?,
            _ => false,
        };
        tx.commit()
            .await
            .map_err(query("commit mid-run usage report"))?;
        if let (Some(stop), Some(turns)) = (outcome.exhausted, turns) {
            stop.confirm(&turns, stop_inserted).await;
        }
        let recorded_through = max_seq.map(|seq| u32::try_from(seq.max(0)).unwrap_or(u32::MAX));
        Ok((recorded_through, outcome.allowed, spent))
    }
}
