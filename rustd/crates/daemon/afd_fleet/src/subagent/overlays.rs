//! `share`-mode overlay loading and report-to-rollup translation helpers.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_wire::subagent_verb::ShareOverlay;
use af_wire::turn::TurnKind;
use afd_billing::Nanos;
use sqlx::{Connection as _, PgConnection};

use crate::error::{Result, query};
use crate::run::commit::TerminalReport;
use crate::run::sql as run_sql;
use crate::run::store::Runs;

use super::rollup::{RollupOutcome, SettleNotice};
use super::{CancelTarget, LaneLineage, MAX_SHARE_OVERLAYS, sql};

const CONTEXT_OVERLAYS: &str = "load subagent share overlays";

#[derive(Debug, sqlx::FromRow)]
struct ActiveAttemptRow {
    run_id: Uuid7,
    runner_id: Uuid7,
}

impl Runs {
    /// Loads pending settled `share` child overlays embedded in `loops.active_turns` for
    /// a waking parent lane.
    ///
    /// # Errors
    /// Reports datastore failures.
    pub(crate) async fn load_share_overlays(
        &self,
        lane_id: &Uuid7,
    ) -> Result<Vec<ShareOverlay<'static>>> {
        let mut connection = self.pool().acquire().await?;
        let raw_list: Vec<String> = sqlx::query_scalar(sql::LOAD_SHARE_OVERLAYS)
            .bind(lane_id)
            .bind(TurnKind::SubagentMsg.as_str())
            .bind(MAX_SHARE_OVERLAYS)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_OVERLAYS))?;
        let mut overlays = Vec::with_capacity(raw_list.len());
        for raw in &raw_list {
            if let Ok(parsed) = serde_json::from_str::<ShareOverlay<'_>>(raw) {
                overlays.push(into_owned_overlay(parsed));
            }
        }
        Ok(overlays)
    }

    /// Builds and applies the parent wakeup + durable-task rollup for a settling
    /// subagent report inside the report's open transaction.
    pub(crate) async fn rollup_reported_subagent(
        &self,
        connection: &mut PgConnection,
        report: &TerminalReport<'_>,
        model_nanos: Nanos,
    ) -> Result<Option<RollupOutcome>> {
        if !report.run.is_subagent() {
            return Ok(None);
        }
        let status = if report.outcome.verdict.waiting() {
            "waiting"
        } else if report.outcome.verdict.succeeded() {
            af_core::lane::status::COMPLETED
        } else {
            af_core::lane::status::FAILED
        };
        let message = if report.outcome.verdict.failed() {
            report
                .outcome
                .verdict
                .detail()
                .filter(|detail| !detail.is_empty())
                .unwrap_or(report.outcome.response_text)
        } else {
            report.outcome.response_text
        };
        let outcome = self
            .rollup_subagent_settle(
                connection,
                SettleNotice {
                    child_lane_id: &report.run.lane_id,
                    status,
                    message,
                    share_overlay: report
                        .outcome
                        .verdict
                        .succeeded()
                        .then_some(report.share_overlay)
                        .flatten(),
                    model_nanos,
                    now: report.now,
                },
            )
            .await?;
        Ok(Some(outcome))
    }

    /// Cancels every lane in the tree containing `lane_id` inside an open
    /// transaction and returns active attempts needing `Down::Cancel`.
    pub(crate) async fn cancel_tree_in_tx(
        &self,
        connection: &mut PgConnection,
        lane_id: &Uuid7,
    ) -> Result<Vec<CancelTarget>> {
        let Some(lineage) = sqlx::query_as::<_, LaneLineage>(sql::LOAD_LANE_LINEAGE)
            .bind(lane_id)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_OVERLAYS))?
        else {
            return Ok(Vec::new());
        };
        let active: Vec<ActiveAttemptRow> = sqlx::query_as(sql::KILL_ROOT_AND_DESCENDANTS)
            .bind(&lineage.root_thread_id)
            .bind(af_core::lane::status::CANCELLED)
            .bind(run_sql::RUN_STATUS_ACTIVE)
            .bind(af_core::turn::status::CANCELLED)
            .bind(af_core::lane::lane_type::SUBAGENT)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_OVERLAYS))?;
        Ok(active
            .into_iter()
            .map(|row| CancelTarget {
                runner_id: row.runner_id,
                run_id: row.run_id,
            })
            .collect())
    }

    /// Cancels every lane in the tree containing `lane_id` after the task's
    /// running time or the payer's wallet is exhausted and publishes `Down::Cancel` to all active runners.
    pub(crate) async fn cancel_lane_tree_on_exhaustion(&self, lane_id: &Uuid7) {
        let mut connection = match self.pool().acquire().await {
            Ok(connection) => connection,
            Err(error) => {
                log_exhaustion_cancel_failed(lane_id, "acquire", &crate::Error::from(error));
                return;
            }
        };
        let mut tx = match connection.begin().await {
            Ok(tx) => tx,
            Err(error) => {
                log_exhaustion_cancel_failed(lane_id, "begin", &query(CONTEXT_OVERLAYS)(error));
                return;
            }
        };
        let targets = match self.cancel_tree_in_tx(&mut tx, lane_id).await {
            Ok(targets) => targets,
            Err(error) => {
                let _rolled_back = tx.rollback().await;
                log_exhaustion_cancel_failed(lane_id, "cancel_tree", &error);
                return;
            }
        };
        if let Err(error) = tx.commit().await {
            log_exhaustion_cancel_failed(lane_id, "commit", &query(CONTEXT_OVERLAYS)(error));
            return;
        }
        if !targets.is_empty() {
            super::kill::publish_cancels(self, &targets).await;
        }
    }
}

fn log_exhaustion_cancel_failed(lane_id: &Uuid7, stage: &'static str, error: &crate::Error) {
    use af_core::error_code::{Coded as _, Logged};
    let Logged { error_code, reason } = error.logged();
    let lane_id = lane_id.as_str();
    let event = "subagent_exhaustion_cancel_failed";
    tracing::error!(event, stage, lane_id, error_code, reason);
}

fn into_owned_overlay(overlay: ShareOverlay<'_>) -> ShareOverlay<'static> {
    ShareOverlay {
        child_lane_id: Cow::Owned(overlay.child_lane_id.into_owned()),
        role: Cow::Owned(overlay.role.into_owned()),
        branch: Cow::Owned(overlay.branch.into_owned()),
        checkpoint_id: overlay
            .checkpoint_id
            .map(|value| Cow::Owned(value.into_owned())),
        diff_patch: overlay
            .diff_patch
            .map(|value| Cow::Owned(value.into_owned())),
    }
}
