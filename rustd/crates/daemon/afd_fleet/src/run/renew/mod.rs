//! Mid-run usage accounting (`Up::UsageReport`).
//!
//! Liveness belongs to the runner's single host-connection heartbeat
//! (`runner.connections`), so active runs issue zero mid-run `UPDATE`s to
//! `thread.runs` or `thread.threads`. Instead, runners stream each completed
//! model request through [`RunService::record_usage_report`], which validates
//! ownership and fencing, prices the lines, records them idempotently, and
//! answers the highest recorded request sequence.

use std::sync::Arc;

use af_core::id::Uuid7;
use af_wire::usage::{LineKind, RequestUsage};
use jiff::Timestamp;
use sqlx::Connection as _;

use crate::error::{Result, query, run_cancelled, run_lost, run_not_found, stale_fence};
use crate::run::pull::RunService;
use crate::run::sql;
use crate::run::store::Runs;
use crate::run::usage::{Pricing, Slice};

/// Statement name, for the context a query failure carries.
const CONTEXT_LOAD: &str = "usage report run load";

type CachedPricing = Result<Arc<Pricing>, Arc<crate::Error>>;
type UsagePricing = (CachedPricing, Arc<Pricing>);

/// The run a mid-run usage or decision check is about, as the row holds it.
#[derive(Debug, Clone)]
pub struct Renewing {
    /// The `loops.threads` row this attempt executes.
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
    /// Whether the run's effective host-connection or run deadline is still live.
    pub heartbeat_live: bool,
    /// Whether this run owns a durable task.
    pub is_durable_task: bool,
    /// Current authoritative connection owner recorded on `runner.runners`.
    pub host_connection_id: Option<Uuid7>,
    /// Catalogue version read alongside the run, when available for price caching.
    pub catalogue_version: Option<i64>,
}

struct UsageRead {
    run: Renewing,
    recorded_through: Option<u32>,
}

struct UsageWriteLoad {
    run: Renewing,
    slice: Option<Slice>,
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

    async fn load_for_usage_read_on(
        connection: &mut sqlx::PgConnection,
        run_id: &Uuid7,
        runner_id: &Uuid7,
    ) -> Result<Option<UsageRead>> {
        let found: Option<RunForUsageRead> = sqlx::query_as(sql::renew::SELECT_RUN_FOR_USAGE)
            .bind(run_id)
            .bind(runner_id)
            .bind(LineKind::Model.as_str())
            .fetch_optional(connection)
            .await
            .map_err(query(CONTEXT_LOAD))?;
        Ok(found.map(UsageRead::from))
    }

    async fn load_for_usage_write_on(
        connection: &mut sqlx::PgConnection,
        run_id: &Uuid7,
        runner_id: &Uuid7,
    ) -> Result<Option<UsageWriteLoad>> {
        let found: Option<RunForUsageWrite> =
            sqlx::query_as(sql::renew::SELECT_RUN_FOR_USAGE_WRITE)
                .bind(run_id)
                .bind(runner_id)
                .fetch_optional(connection)
                .await
                .map_err(query(CONTEXT_LOAD))?;
        Ok(found.map(UsageWriteLoad::from))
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
    thread_id: Uuid7,
    thread_type: String,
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
    heartbeat_live: bool,
    is_durable_task: bool,
    host_connection_id: Option<Uuid7>,
    catalogue_version: Option<i64>,
}

/// [`sql::renew::SELECT_RUN_FOR_USAGE`]'s row for empty-line usage reports.
#[derive(sqlx::FromRow)]
struct RunForUsageRead {
    #[sqlx(flatten)]
    base: RunForRenew,
    recorded_through: Option<i64>,
}

/// [`sql::renew::SELECT_RUN_FOR_USAGE_WRITE`]'s row for locked mid-run usage writes.
#[derive(sqlx::FromRow)]
struct RunForUsageWrite {
    #[sqlx(flatten)]
    base: RunForRenew,
    slice_checked_at: jiff_sqlx::Timestamp,
    started_at: jiff_sqlx::Timestamp,
    fleet_name: Option<String>,
    turn_id: Uuid7,
    turn_exists: bool,
}

impl From<RunForRenew> for Renewing {
    fn from(row: RunForRenew) -> Self {
        Self {
            lane_id: row.thread_id,
            lane_type: row.thread_type,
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
            heartbeat_live: row.heartbeat_live,
            is_durable_task: row.is_durable_task,
            host_connection_id: row.host_connection_id,
            catalogue_version: row.catalogue_version,
        }
    }
}

impl From<RunForUsageRead> for UsageRead {
    fn from(row: RunForUsageRead) -> Self {
        Self {
            run: Renewing::from(row.base),
            recorded_through: row
                .recorded_through
                .map(|seq| u32::try_from(seq.max(0)).unwrap_or(u32::MAX)),
        }
    }
}

impl From<RunForUsageWrite> for UsageWriteLoad {
    fn from(row: RunForUsageWrite) -> Self {
        let run = Renewing::from(row.base);
        let slice = row.turn_exists.then(|| Slice {
            runtime_seq: 0,
            checked_at: row.slice_checked_at.to_jiff(),
            started_at: row.started_at.to_jiff(),
            runtime_ms: 0,
            tenant_id: run.tenant_id.clone(),
            workspace_id: run.workspace_id.clone(),
            fleet_id: run.fleet_id.clone(),
            fleet_name: row.fleet_name,
            turn_id: row.turn_id,
        });
        Self { run, slice }
    }
}

enum UsageTxOutcome {
    Committed {
        run: Renewing,
        posture: afd_billing::rates::Posture,
        cached: CachedPricing,
        recorded_through: Option<u32>,
        task_allowed: bool,
    },
    ColdMiss {
        run: Renewing,
        posture: afd_billing::rates::Posture,
    },
}

fn validate_usage_fence(run: &Renewing, attempt_id: &Uuid7, fencing_token: u64) -> Result<()> {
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
                UsageTxOutcome::Committed {
                    run,
                    posture,
                    cached,
                    recorded_through,
                    task_allowed,
                } => {
                    if !task_allowed {
                        drop(connection);
                        self.runs.cancel_lane_tree_on_exhaustion(&run.lane_id).await;
                        return Err(run_lost());
                    }
                    if run.cancelled {
                        return Err(run_cancelled());
                    }
                    if !self.run_still_live(&run) {
                        return Err(run_lost());
                    }
                    return self
                        .finish_usage_funds_check(
                            connection,
                            &run,
                            attempt_id,
                            posture,
                            cached,
                            now,
                            recorded_through,
                        )
                        .await;
                }
            }
        }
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

    #[expect(
        clippy::too_many_arguments,
        reason = "internal helper bundling the transaction's already-validated inputs"
    )]
    async fn record_usage_in_tx(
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
            Ok(outcome @ UsageTxOutcome::Committed { .. }) => {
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
        let (cached, pricing) = if let Some(pair) = preloaded {
            pair
        } else {
            let Some(hit) = self
                .runs
                .prices()
                .get_cached(
                    posture,
                    &loaded.run.provider,
                    &loaded.run.model,
                    loaded.run.catalogue_version,
                )
                .await
            else {
                return Ok(UsageTxOutcome::ColdMiss {
                    run: loaded.run,
                    posture,
                });
            };
            (Ok(Arc::clone(&hit)), hit)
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
        Ok(UsageTxOutcome::Committed {
            run: loaded.run,
            posture,
            cached,
            recorded_through,
            task_allowed,
        })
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
