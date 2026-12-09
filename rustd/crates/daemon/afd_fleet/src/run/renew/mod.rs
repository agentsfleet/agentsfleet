//! Mid-run usage accounting (`Up::UsageReport`).
//!
//! Liveness belongs to the runner's single host-connection lease
//! (`runner.connections`), so active runs issue zero mid-run `UPDATE`s to
//! `thread.runs` or `thread.threads`. Instead, runners stream each completed
//! model request through [`RunService::record_usage_report`], which validates
//! ownership and fencing, prices the lines, records them idempotently, and
//! answers the highest recorded request sequence.

use af_core::id::Uuid7;
use af_wire::usage::RequestUsage;
use jiff::Timestamp;

use crate::error::{Result, query, run_cancelled, run_lost, run_not_found, stale_fence};
use crate::run::pull::RunService;
use crate::run::sql;
use crate::run::store::Runs;
use crate::run::usage::Pricing;

/// Statement name, for the context a query failure carries.
const CONTEXT_LOAD: &str = "usage report run load";

/// The run a mid-run usage or decision check is about, as the row holds it.
#[derive(Debug, Clone)]
pub struct Renewing {
    /// The `exec.lanes` row this attempt executes.
    pub lane_id: Uuid7,
    /// The lane category (`chat`, `task`, `subagent`).
    pub lane_type: String,
    /// A committed Kill survives notification loss and refuses further execution.
    pub cancelled: bool,
    /// The tenant whose balance gates continued execution.
    pub tenant_id: Uuid7,
    /// The fleet whose own ceiling gates it too.
    pub fleet_id: Uuid7,
    /// The workspace the ceiling is scoped in.
    pub workspace_id: Uuid7,
    /// The billing posture resolved at issue.
    pub posture: String,
    /// The provider resolved at issue.
    pub provider: String,
    /// The model resolved at issue.
    pub model: String,
    /// Whether the run is still `active`.
    pub status: String,
    /// Fencing token minted on this run row.
    pub run_fence: i64,
    /// Current live fencing token on the owning lane row.
    pub live_fence: i64,
    /// Currently active attempt recorded on the owning lane row.
    pub live_attempt_id: Option<Uuid7>,
    /// Whether the run's effective host-connection or run lease is still live.
    pub lease_live: bool,
    /// Whether this run owns a durable task.
    pub is_durable_task: bool,
    /// Current authoritative connection owner recorded on `runner.runners`.
    pub host_connection_id: Option<Uuid7>,
    /// Catalogue version read alongside the run, when available for price caching.
    pub catalogue_version: Option<i64>,
}

impl Runs {
    /// The run `run_id` names, if it belongs to `runner_id`.
    ///
    /// # Errors
    /// Reports a datastore that would not answer, and a row whose identifier
    /// columns are not identifiers.
    pub async fn load_for_renew(
        &self,
        run_id: &Uuid7,
        runner_id: &Uuid7,
    ) -> Result<Option<Renewing>> {
        let mut connection = self.pool().acquire().await?;
        Self::load_for_renew_on(&mut connection, run_id, runner_id).await
    }

    pub(crate) async fn load_for_usage(
        &self,
        run_id: &Uuid7,
        runner_id: &Uuid7,
    ) -> Result<Option<Renewing>> {
        let mut connection = self.pool().acquire().await?;
        let found: Option<RunForRenew> = sqlx::query_as(sql::renew::SELECT_RUN_FOR_USAGE)
            .bind(run_id)
            .bind(runner_id)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_LOAD))?;
        Ok(found.map(Renewing::from))
    }

    pub(crate) async fn load_for_renew_on(
        connection: &mut sqlx::PgConnection,
        run_id: &Uuid7,
        runner_id: &Uuid7,
    ) -> Result<Option<Renewing>> {
        let found: Option<RunForRenew> = sqlx::query_as(sql::renew::SELECT_RUN_FOR_RENEW)
            .bind(run_id)
            .bind(runner_id)
            .fetch_optional(connection)
            .await
            .map_err(query(CONTEXT_LOAD))?;
        Ok(found.map(Renewing::from))
    }
}

/// [`sql::renew::SELECT_RUN_FOR_RENEW`]'s row, retaining native identifiers.
#[derive(sqlx::FromRow)]
struct RunForRenew {
    lane_id: Uuid7,
    lane_type: String,
    cancelled: bool,
    tenant_id: Uuid7,
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    posture: String,
    provider: String,
    model: String,
    status: String,
    run_fence: i64,
    live_fence: i64,
    live_attempt_id: Option<Uuid7>,
    lease_live: bool,
    is_durable_task: bool,
    host_connection_id: Option<Uuid7>,
    catalogue_version: Option<i64>,
}

impl From<RunForRenew> for Renewing {
    fn from(row: RunForRenew) -> Self {
        Self {
            lane_id: row.lane_id,
            lane_type: row.lane_type,
            cancelled: row.cancelled,
            tenant_id: row.tenant_id,
            fleet_id: row.fleet_id,
            workspace_id: row.workspace_id,
            posture: row.posture,
            provider: row.provider,
            model: row.model,
            status: row.status,
            run_fence: row.run_fence,
            live_fence: row.live_fence,
            live_attempt_id: row.live_attempt_id,
            lease_live: row.lease_live,
            is_durable_task: row.is_durable_task,
            host_connection_id: row.host_connection_id,
            catalogue_version: row.catalogue_version,
        }
    }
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
        let Some(run) = self.runs.load_for_usage(attempt_id, runner_id).await? else {
            return Err(run_not_found());
        };
        let presented_fence = i64::try_from(fencing_token).ok();
        let attempt_matches = run
            .live_attempt_id
            .as_ref()
            .is_none_or(|live| live == attempt_id);
        if presented_fence != Some(run.run_fence)
            || run.run_fence < run.live_fence
            || !attempt_matches
        {
            return Err(stale_fence());
        }
        let posture = Pricing::posture_of(&run.posture)?;
        let (cached, pricing) = self.load_usage_pricing(&run, posture, attempt_id).await;
        let (recorded_through, task_allowed, spent_nanos) = self
            .runs
            .record_usage_lines(runner_id, attempt_id, &pricing, lines, now)
            .await?;
        if run.lane_type == af_core::lane::lane_type::SUBAGENT && spent_nanos.as_i64() > 0 {
            let exhausted_targets = self
                .runs
                .rollup_subagent_midrun_usage(&run.lane_id, spent_nanos)
                .await?;
            if !exhausted_targets.is_empty() {
                return Err(run_cancelled());
            }
        }
        if !task_allowed {
            self.runs.cancel_lane_tree_for_budget(&run.lane_id).await;
            return Err(run_lost());
        }
        if run.cancelled {
            return Err(run_cancelled());
        }
        let connection_ok = self
            .runs
            .active_connection()
            .is_none_or(|conn| run.host_connection_id.as_ref() == Some(conn));
        if run.status != sql::RUN_STATUS_ACTIVE || !run.lease_live || !connection_ok {
            return Err(run_lost());
        }
        let estimate = match &cached {
            Ok(pricing) => afd_billing::Accounts::estimate_from(pricing.book(), posture, now)
                .map_err(|fault| std::sync::Arc::new(crate::Error::from(fault))),
            Err(fault) => Err(std::sync::Arc::clone(fault)),
        };
        if let Err(err) = self
            .funds_cover_at(&run, attempt_id, attempt_id.as_str(), spent_nanos, estimate)
            .await
        {
            self.runs.cancel_lane_tree_for_budget(&run.lane_id).await;
            return Err(err);
        }
        Ok(recorded_through)
    }

    async fn load_usage_pricing(
        &self,
        run: &Renewing,
        posture: afd_billing::rates::Posture,
        attempt_id: &Uuid7,
    ) -> (
        Result<std::sync::Arc<Pricing>, std::sync::Arc<crate::Error>>,
        std::sync::Arc<Pricing>,
    ) {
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
            Ok(pricing) => std::sync::Arc::clone(pricing),
            Err(_fault) => std::sync::Arc::new(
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
