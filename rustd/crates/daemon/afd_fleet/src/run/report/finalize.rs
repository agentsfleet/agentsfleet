//! All postcommit effects consume the same committed result and report identity.

use af_core::id::Uuid7;
use af_secrets::Scrub;
use af_wire::report::ReportRequest;
use jiff::Timestamp;

use super::{Reconciled, RunTokens, assembly::reconciled, steps, timing};
use crate::durable_task::PreparedReport;
use crate::run::{commit::Committed, pull::RunService, settle::Reported};
use crate::{Result, error::stale_fence};

pub(super) struct Context<'a> {
    pub(super) runner_id: &'a Uuid7,
    pub(super) request: &'a ReportRequest<'a>,
    pub(super) run_id: &'a Uuid7,
    pub(super) now: Timestamp,
    pub(super) scrub: Option<&'a Scrub>,
}

impl RunService {
    pub(super) async fn finalize_report(
        &self,
        run: Reported,
        committed: Committed,
        durable_task_plan: Option<&PreparedReport>,
        context: Context<'_>,
    ) -> Result<Reconciled> {
        let Context {
            runner_id,
            request,
            run_id,
            now,
            scrub,
        } = context;
        match committed {
            Committed::Fenced { .. } => Err(stale_fence()),
            Committed::AlreadySettled => {
                Self::record_repeat(&run, run_id.as_str());
                let mut result = reconciled(run, true, RunTokens::default(), None);
                result.park = self.replayed_park(runner_id, run_id).await?;
                Ok(result)
            }
            Committed::Settled {
                accepted_park,
                charged,
                tokens,
                closed,
                owed,
                notice,
                folds,
                has_checkpoint_head,
                turn_request_json,
                memory_publishes_workspace,
            } => {
                if let Some(plan) = durable_task_plan {
                    plan.announce().await;
                } else if has_checkpoint_head {
                    crate::durable_task::checkpoint::wake_maintenance(&self.runs.streams()).await;
                }
                let answer = notice
                    .as_deref()
                    .unwrap_or_else(|| request.response_text.as_ref());
                let completed_at = self
                    .announce(
                        runner_id,
                        request,
                        &run,
                        steps::Completion { closed, answer },
                        charged,
                    )
                    .await;
                timing::completed(&run, now, completed_at, request.telemetry.segments);
                if let Some(owing) = owed {
                    self.wake_owed_answer(&owing).await;
                }
                self.announce_folds(&run, run_id.as_str(), folds, answer)
                    .await;
                if matches!(request.outcome, af_wire::report::Outcome::Processed) {
                    self.enqueue_memory_ingest(
                        &run,
                        super::ingest::IngestInputs {
                            answer,
                            turn_request_json: turn_request_json.as_deref(),
                            memory_publishes_workspace,
                            now,
                            scrub,
                        },
                    )
                    .await;
                }
                if matches!(
                    request.outcome,
                    af_wire::report::Outcome::Waiting | af_wire::report::Outcome::Sleeping
                ) {
                    // A connection-approved access request or a short-lived timer that fired
                    // while this run was still settling admits a follow-up turn while the
                    // thread is held, so its wake can miss. Ring again now that the thread is
                    // free so the follow-up starts immediately.
                    afd_bus::wake::publish(&self.runs.streams(), run.fleet_id.clone()).await;
                }
                let mut result = reconciled(run, false, tokens, completed_at);
                result.park = accepted_park.map(|expires_at| af_wire::report::AcceptedPark {
                    run_id: run_id.to_string(),
                    fencing_token: request.fencing_token,
                    expires_at,
                });
                Ok(result)
            }
        }
    }
    async fn replayed_park(
        &self,
        runner: &Uuid7,
        run: &Uuid7,
    ) -> Result<Option<af_wire::report::AcceptedPark>> {
        let mut connection = self.runs.pool().acquire().await?;
        let row: Option<(i64, jiff_sqlx::Timestamp)> =
            sqlx::query_as(crate::run::sql::shared::REPORT_PARK)
                .bind(run)
                .bind(runner)
                .bind(crate::run::sql::RUN_STATUS_REPORTED)
                .fetch_optional(&mut *connection)
                .await
                .map_err(crate::error::query("read current report park receipt"))?;
        row.map(|(fence, until)| {
            Ok(af_wire::report::AcceptedPark {
                run_id: run.to_string(),
                fencing_token: u64::try_from(fence).map_err(|_negative| stale_fence())?,
                expires_at: until.into(),
            })
        })
        .transpose()
    }
}
