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
use super::{CancelTarget, LaneLineage, MAX_SHARE_OVERLAYS, SHARE_OVERLAYS_TOTAL_MAX_BYTES, sql};

const CONTEXT_OVERLAYS: &str = "load subagent share overlays";
const OVERLAY_TRUNCATED_HEADER: &str = "# AGENTSFLEET_OVERLAY_TRUNCATED";

#[derive(Debug, sqlx::FromRow)]
struct ActiveAttemptRow {
    run_id: Uuid7,
    runner_id: Uuid7,
}

impl Runs {
    /// Loads pending settled `share` child overlays embedded in `loops.active_turns` for
    /// a waking parent lane, reusing the caller's connection.
    ///
    /// # Errors
    /// Reports datastore failures.
    pub(crate) async fn load_share_overlays_on(
        connection: &mut PgConnection,
        lane_id: &Uuid7,
    ) -> Result<Vec<ShareOverlay<'static>>> {
        let raw_list: Vec<String> = sqlx::query_scalar(sql::LOAD_SHARE_OVERLAYS)
            .bind(lane_id)
            .bind(TurnKind::SubagentMsg.as_str())
            .bind(MAX_SHARE_OVERLAYS)
            .fetch_all(&mut *connection)
            .await
            .map_err(query(CONTEXT_OVERLAYS))?;
        Ok(decode_share_overlays(&raw_list))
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
        let Ok(mut connection) = self.pool().acquire().await else {
            return;
        };
        let Ok(mut tx) = connection.begin().await else {
            return;
        };
        let Ok(targets) = self.cancel_tree_in_tx(&mut tx, lane_id).await else {
            return;
        };
        if tx.commit().await.is_ok() && !targets.is_empty() {
            super::kill::publish_cancels(self, &targets).await;
        }
    }
}

/// Decodes serialized `share_overlay` JSON entries, skipping unreadable rows, and
/// bounds cumulative patch bytes to [`SHARE_OVERLAYS_TOTAL_MAX_BYTES`].
pub(crate) fn decode_share_overlays(raw_list: &[String]) -> Vec<ShareOverlay<'static>> {
    let mut overlays = Vec::with_capacity(raw_list.len());
    for raw in raw_list {
        if let Ok(parsed) = serde_json::from_str::<ShareOverlay<'_>>(raw) {
            overlays.push(into_owned_overlay(parsed));
        }
    }
    bound_share_overlays(overlays, SHARE_OVERLAYS_TOTAL_MAX_BYTES)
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

fn truncated_overlay_notice(branch: &str) -> String {
    format!(
        "{OVERLAY_TRUNCATED_HEADER}\n\
         # Repository: (branch {branch})\n\
         # Subagent overlay omitted because pending overlays exceeded the 8 MiB frame budget; inspect branch {branch} to reconcile."
    )
}

/// Bounds cumulative `diff_patch` bytes across pending `share` overlays so a
/// parent wakeup frame stays well below `MESSAGE_BYTES_MAX`.
///
/// Any overlay whose patch would push cumulative bytes past `max_total_bytes`
/// keeps its branch metadata and receives a truncation notice in place of the
/// raw patch so the parent always sees the warning and never drops work silently.
pub(crate) fn bound_share_overlays(
    overlays: Vec<ShareOverlay<'static>>,
    max_total_bytes: usize,
) -> Vec<ShareOverlay<'static>> {
    let mut remaining = max_total_bytes;
    overlays
        .into_iter()
        .map(|mut overlay| {
            if let Some(patch) = &overlay.diff_patch {
                if patch.len() <= remaining {
                    remaining = remaining.saturating_sub(patch.len());
                } else {
                    overlay.diff_patch =
                        Some(Cow::Owned(truncated_overlay_notice(&overlay.branch)));
                }
            }
            overlay
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use af_wire::subagent_verb::ShareOverlay;

    use super::{OVERLAY_TRUNCATED_HEADER, SHARE_OVERLAYS_TOTAL_MAX_BYTES, bound_share_overlays};

    #[test]
    fn bound_share_overlays_truncates_overflow_patches_with_notice() {
        let patch_size = 4 * 1024 * 1024;
        let overlays: Vec<ShareOverlay<'static>> = (0..8)
            .map(|index| ShareOverlay {
                child_lane_id: Cow::Owned(format!("child-{index}")),
                role: Cow::Owned(format!("worker-{index}")),
                branch: Cow::Owned(format!("agentsfleet/subagent/child-{index}")),
                checkpoint_id: None,
                diff_patch: Some(Cow::Owned("a".repeat(patch_size))),
            })
            .collect();

        let bounded = bound_share_overlays(overlays, SHARE_OVERLAYS_TOTAL_MAX_BYTES);
        assert_eq!(bounded.len(), 8, "overflow overlays must never be dropped");

        let mut total_patch_bytes = 0_usize;
        for (index, overlay) in bounded.iter().enumerate() {
            let patch = overlay.diff_patch.as_deref().unwrap_or_default();
            total_patch_bytes += patch.len();
            if index < 2 {
                assert_eq!(patch.len(), patch_size, "overlay {index} fits within 8 MiB");
            } else {
                assert!(
                    patch.starts_with(OVERLAY_TRUNCATED_HEADER),
                    "overlay {index} must carry truncation notice"
                );
                assert!(
                    patch.contains(overlay.branch.as_ref()),
                    "overlay {index} notice must name its branch"
                );
            }
        }

        // Two full 4 MiB patches plus six short notices stay far under MESSAGE_BYTES_MAX.
        assert!(
            total_patch_bytes < SHARE_OVERLAYS_TOTAL_MAX_BYTES + 6 * 512,
            "total patch bytes {total_patch_bytes} exceeded budget + notice overhead"
        );
        assert!(total_patch_bytes < af_wire::protocol::MESSAGE_BYTES_MAX);
    }
}
