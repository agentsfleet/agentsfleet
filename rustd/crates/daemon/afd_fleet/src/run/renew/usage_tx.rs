//! Transactional mid-run usage writes and price-cache lookup.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_wire::usage::RequestUsage;
use jiff::Timestamp;
use sqlx::Connection as _;

use super::Renewing;
use super::usage::{CachedPricing, UsagePricing, validate_usage_fence};
use crate::error::{Result, query, run_not_found};
use crate::run::pull::RunService;
use crate::run::store::Runs;
use crate::run::usage::Pricing;

pub(super) struct CommittedUsage {
    pub(super) run: Renewing,
    pub(super) posture: afd_billing::rates::Posture,
    pub(super) cached: CachedPricing,
    pub(super) recorded_through: Option<u32>,
    pub(super) task_allowed: bool,
}

pub(super) enum UsageTxOutcome {
    Committed(CommittedUsage),
    ColdMiss {
        run: Renewing,
        posture: afd_billing::rates::Posture,
    },
}

impl RunService {
    #[expect(
        clippy::too_many_arguments,
        reason = "internal helper bundling the transaction's already-validated inputs"
    )]
    pub(super) async fn record_usage_in_tx(
        &self,
        connection: &mut sqlx::PgConnection,
        runner_id: &Uuid7,
        attempt_id: &Uuid7,
        fencing_token: u64,
        lines: &[RequestUsage],
        now: Timestamp,
        preloaded: Option<UsagePricing>,
    ) -> Result<UsageTxOutcome> {
        let mut tx = connection
            .begin()
            .await
            .map_err(query("begin mid-run usage report"))?;
        let step = self
            .run_usage_tx_body(
                &mut tx,
                runner_id,
                attempt_id,
                fencing_token,
                lines,
                now,
                preloaded,
            )
            .await;
        match step {
            Ok(outcome @ UsageTxOutcome::Committed(_)) => {
                tx.commit()
                    .await
                    .map_err(query("commit mid-run usage report"))?;
                Ok(outcome)
            }
            Ok(outcome @ UsageTxOutcome::ColdMiss { .. }) => {
                tx.rollback()
                    .await
                    .map_err(query("rollback cold price cache miss"))?;
                Ok(outcome)
            }
            Err(err) => {
                let _rolled_back = tx.rollback().await;
                Err(err)
            }
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal helper running inside the mid-run usage transaction"
    )]
    async fn run_usage_tx_body(
        &self,
        tx: &mut sqlx::PgConnection,
        runner_id: &Uuid7,
        attempt_id: &Uuid7,
        fencing_token: u64,
        lines: &[RequestUsage],
        now: Timestamp,
        preloaded: Option<UsagePricing>,
    ) -> Result<UsageTxOutcome> {
        let Some(loaded) = Runs::load_for_usage_write_on(tx, attempt_id, runner_id).await? else {
            return Err(run_not_found());
        };
        validate_usage_fence(&loaded.run, attempt_id, fencing_token)?;
        let posture = Pricing::posture_of(&loaded.run.posture)?;
        let Some((cached, pricing)) = self
            .resolve_cached_pricing(&loaded.run, posture, preloaded)
            .await
        else {
            return Ok(UsageTxOutcome::ColdMiss {
                run: loaded.run,
                posture,
            });
        };
        let settlement = loaded
            .slice
            .map(|slice| pricing.settlement(attempt_id, slice, lines))
            .transpose()?
            .flatten();
        let subagent_lane_id = (loaded.run.lane_type == af_core::lane::lane_type::SUBAGENT)
            .then_some(&loaded.run.lane_id);
        let (recorded_through, task_allowed, _spent_nanos) = self
            .runs
            .log_usage_lines_in_tx(
                tx,
                attempt_id,
                settlement.as_ref(),
                loaded.run.is_durable_task,
                subagent_lane_id,
                now,
            )
            .await?;
        Ok(UsageTxOutcome::Committed(CommittedUsage {
            run: loaded.run,
            posture,
            cached,
            recorded_through,
            task_allowed,
        }))
    }

    async fn resolve_cached_pricing(
        &self,
        run: &Renewing,
        posture: afd_billing::rates::Posture,
        preloaded: Option<UsagePricing>,
    ) -> Option<UsagePricing> {
        if let Some(pair) = preloaded {
            return Some(pair);
        }
        let hit = self
            .runs
            .prices()
            .get_cached(posture, &run.provider, &run.model, run.catalogue_version)
            .await?;
        Some((Ok(Arc::clone(&hit)), hit))
    }
}
