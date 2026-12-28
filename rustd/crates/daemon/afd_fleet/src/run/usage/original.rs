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
    ) -> Result<Option<(Settlement, bool)>> {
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
        slice.and_then(SliceColumns::into_slice_with_task).map_or(
            Ok(None),
            |(slice, has_durable_task)| {
                Ok(self
                    .settlement(run, slice, requests)?
                    .map(|settlement| (settlement, has_durable_task)))
            },
        )
    }
}

impl crate::run::Runs {
    /// Financial acknowledgement for a fenced report without advancing runtime
    /// or modifying `loops.runs`.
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
        let recorded = pricing
            .original_requests(&mut tx, run, runner, requests)
            .await?;
        if let Some((ref settlement, has_durable_task)) = recorded {
            super::log_measured(&mut tx, self.entropy(), now, settlement, has_durable_task).await?;
        }
        tx.commit()
            .await
            .map_err(query("commit original request accounting"))?;
        Ok(recorded.map(|(settlement, _)| settlement))
    }

    /// Reads the highest recorded model request sequence for `run` on an
    /// already-held connection.
    pub(crate) async fn read_recorded_through_on(
        connection: &mut PgConnection,
        run: &Uuid7,
    ) -> Result<Option<u32>> {
        let max_seq: Option<i64> = sqlx::query_scalar(sql::renew::SELECT_RECORDED_THROUGH)
            .bind(run)
            .bind(LineKind::Model.as_str())
            .fetch_one(connection)
            .await
            .map_err(query("read highest recorded usage sequence"))?;
        Ok(max_seq.map(|seq| u32::try_from(seq.max(0)).unwrap_or(u32::MAX)))
    }

    /// Records mid-run model request lines idempotently inside the caller's
    /// already-locked transaction and answers the highest recorded model
    /// sequence together with whether the run's durable task is still running.
    /// When `subagent_lane_id` is present, rolls newly spent `model_nanos` into
    /// any owning root durable task inside the same transaction.
    pub(crate) async fn log_usage_lines_in_tx(
        &self,
        tx: &mut PgConnection,
        run: &Uuid7,
        settlement: Option<&Settlement>,
        has_durable_task: bool,
        subagent_lane_id: Option<&Uuid7>,
        now: jiff::Timestamp,
    ) -> Result<(Option<u32>, bool, afd_billing::Nanos)> {
        let Some(settled) = settlement else {
            let recorded_through = Self::read_recorded_through_on(tx, run).await?;
            return Ok((recorded_through, true, afd_billing::Nanos::ZERO));
        };
        let subagent_task_id = if let Some(lane_id) = subagent_lane_id {
            self.lock_subagent_root_durable_task(tx, lane_id).await?
        } else {
            None
        };
        let (task_running, spent, recorded_through) =
            super::log_measured_with_max_seq(tx, self.entropy(), now, settled, has_durable_task)
                .await?;
        if let Some(task_id) = subagent_task_id
            && spent.as_i64() > 0
        {
            self.rollup_durable_task_nanos(tx, &task_id, spent).await?;
        }
        Ok((recorded_through, task_running, spent))
    }
}
