//! Mid-run usage report handling, liveness gating, and post-commit funds checks.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_wire::usage::RequestUsage;
use jiff::Timestamp;

use super::Renewing;
use super::usage_tx::{CommittedUsage, UsageTxOutcome};
use crate::error::{Result, run_cancelled, run_lost, run_not_found, stale_fence};
use crate::run::pull::RunService;
use crate::run::sql;
use crate::run::store::Runs;
use crate::run::usage::Pricing;

pub(super) type CachedPricing = Result<Arc<Pricing>, Arc<crate::Error>>;
pub(super) type UsagePricing = (CachedPricing, Arc<Pricing>);

pub(super) fn validate_usage_fence(
    run: &Renewing,
    attempt_id: &Uuid7,
    fencing_token: u64,
) -> Result<()> {
    let presented_fence = i64::try_from(fencing_token).ok();
    let attempt_matches = run
        .live_attempt_id
        .as_ref()
        .is_none_or(|live| live == attempt_id);
    if presented_fence != Some(run.run_fence) || run.run_fence < run.live_fence || !attempt_matches
    {
        return Err(stale_fence());
    }
    Ok(())
}

impl RunService {
    /// Records completed model request lines for a live run without updating
    /// `thread.runs` or `thread.threads`, answering the highest recorded model
    /// request sequence.
    ///
    /// # Errors
    /// Refuses unknown runs (`404`), stale fencing tokens (`409`), cancelled or
    /// lost attempts, and exhausted tenant balances; known request lines are
    /// recorded idempotently before cancellation or balance refusals are raised.
    pub async fn record_usage_report(
        &self,
        runner_id: &Uuid7,
        attempt_id: &Uuid7,
        fencing_token: u64,
        lines: &[RequestUsage],
        now: Timestamp,
    ) -> Result<Option<u32>> {
        if lines.is_empty() {
            return self
                .record_empty_usage_report(runner_id, attempt_id, fencing_token, now)
                .await;
        }
        let mut preloaded: Option<UsagePricing> = None;
        loop {
            let mut connection = self.runs.pool().acquire().await?;
            match self
                .record_usage_in_tx(
                    &mut connection,
                    runner_id,
                    attempt_id,
                    fencing_token,
                    lines,
                    now,
                    preloaded.take(),
                )
                .await?
            {
                UsageTxOutcome::ColdMiss { run, posture } => {
                    drop(connection);
                    preloaded = Some(self.load_usage_pricing(&run, posture, attempt_id).await);
                }
                UsageTxOutcome::Committed(committed) => {
                    return self
                        .finish_committed_usage(connection, attempt_id, now, committed)
                        .await;
                }
            }
        }
    }

    async fn finish_committed_usage(
        &self,
        connection: sqlx::pool::PoolConnection<sqlx::Postgres>,
        attempt_id: &Uuid7,
        now: Timestamp,
        committed: CommittedUsage,
    ) -> Result<Option<u32>> {
        if !committed.task_allowed {
            drop(connection);
            self.runs
                .cancel_lane_tree_on_exhaustion(&committed.run.lane_id)
                .await;
            return Err(run_lost());
        }
        if committed.run.cancelled {
            return Err(run_cancelled());
        }
        if !self.run_still_live(&committed.run) {
            return Err(run_lost());
        }
        self.finish_usage_funds_check(
            connection,
            &committed.run,
            attempt_id,
            committed.posture,
            committed.cached,
            now,
            committed.recorded_through,
        )
        .await
    }

    async fn record_empty_usage_report(
        &self,
        runner_id: &Uuid7,
        attempt_id: &Uuid7,
        fencing_token: u64,
        now: Timestamp,
    ) -> Result<Option<u32>> {
        let mut preloaded: Option<CachedPricing> = None;
        loop {
            let mut connection = self.runs.pool().acquire().await?;
            let Some(loaded) =
                Runs::load_for_usage_read_on(&mut connection, attempt_id, runner_id).await?
            else {
                return Err(run_not_found());
            };
            validate_usage_fence(&loaded.run, attempt_id, fencing_token)?;
            let posture = Pricing::posture_of(&loaded.run.posture)?;
            if loaded.run.cancelled {
                return Err(run_cancelled());
            }
            if !self.run_still_live(&loaded.run) {
                return Err(run_lost());
            }
            let cached = if let Some(cached) = preloaded.take() {
                cached
            } else if let Some(hit) = self
                .runs
                .prices()
                .get_cached(
                    posture,
                    &loaded.run.provider,
                    &loaded.run.model,
                    loaded.run.catalogue_version,
                )
                .await
            {
                Ok(hit)
            } else {
                drop(connection);
                let (cached, _pricing) = self
                    .load_usage_pricing(&loaded.run, posture, attempt_id)
                    .await;
                preloaded = Some(cached);
                continue;
            };
            return self
                .finish_usage_funds_check(
                    connection,
                    &loaded.run,
                    attempt_id,
                    posture,
                    cached,
                    now,
                    loaded.recorded_through,
                )
                .await;
        }
    }

    fn run_still_live(&self, run: &Renewing) -> bool {
        let connection_ok = self
            .runs
            .active_connection()
            .is_none_or(|conn| run.host_connection_id.as_ref() == Some(conn));
        run.status == sql::RUN_STATUS_ACTIVE && run.heartbeat_live && connection_ok
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal helper finalizing post-commit funds check on the held connection"
    )]
    async fn finish_usage_funds_check(
        &self,
        connection: sqlx::pool::PoolConnection<sqlx::Postgres>,
        run: &Renewing,
        attempt_id: &Uuid7,
        posture: afd_billing::rates::Posture,
        cached: CachedPricing,
        now: Timestamp,
        recorded_through: Option<u32>,
    ) -> Result<Option<u32>> {
        let estimate = cached.and_then(|pricing| {
            afd_billing::Accounts::estimate_from(pricing.book(), posture, now)
                .map_err(|fault| Arc::new(crate::Error::from(fault)))
        });
        if let Err(err) = self
            .funds_cover_at(
                Some(connection),
                run,
                attempt_id,
                attempt_id.as_str(),
                estimate,
            )
            .await
        {
            self.runs.cancel_lane_tree_on_exhaustion(&run.lane_id).await;
            return Err(err);
        }
        Ok(recorded_through)
    }

    async fn load_usage_pricing(
        &self,
        run: &Renewing,
        posture: afd_billing::rates::Posture,
        attempt_id: &Uuid7,
    ) -> UsagePricing {
        let cached = self
            .runs
            .prices()
            .try_get_or_load(
                self.runs.pool(),
                posture,
                &run.provider,
                &run.model,
                run.catalogue_version,
            )
            .await;
        let pricing = match &cached {
            Ok(pricing) => Arc::clone(pricing),
            Err(_fault) => Arc::new(
                Pricing::load(
                    self.runs.pool(),
                    posture,
                    &run.provider,
                    &run.model,
                    attempt_id.as_str(),
                )
                .await,
            ),
        };
        (cached, pricing)
    }
}
