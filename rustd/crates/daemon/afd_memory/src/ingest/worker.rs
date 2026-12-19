//! Background worker draining `memory.ingest_jobs` into a [`MemoryBackend`].
//!
//! Mirrors `afd_outbound::worker`: claims pending rows with `FOR UPDATE SKIP LOCKED`,
//! releases the Postgres connection BEFORE making any vendor HTTP call, and marks
//! each job completed, retried with bounded backoff, or abandoned.

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_observability::metrics::label::memory::{MemoryBackendKind, MemoryOpOutcome};
use af_observability::producers::memory as memory_metrics;
use afd_bus::Subscription;
use afd_db::Db;
use jiff::Timestamp;
use sqlx::Acquire as _;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::backend::{MemoryBackend, MemoryScope, ScrubbedTurn, log_degraded};
use crate::error::{self, Result};
use crate::ingest::sql;

const BATCH_LIMIT: i64 = 8;
const DEFAULT_MAX_ATTEMPTS: i32 = 5;
const DEFAULT_INGEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Retry delay used ONLY after a Postgres read/write error, never when idle.
const DB_ERROR_RETRY: Duration = Duration::from_secs(5);
/// Minimum sleep floor when a zero-progress pass still sees a locked due row.
const CONTENDED_RETRY_FLOOR: Duration = Duration::from_millis(200);
const CLAIM_HOLD: Duration = Duration::from_secs(60);
const BASE_BACKOFF_SECS: u64 = 2;

const _: () = assert!(DEFAULT_INGEST_TIMEOUT.as_secs() * 3 < CLAIM_HOLD.as_secs());

#[derive(Debug, sqlx::FromRow)]
struct ClaimedJob {
    id: Uuid7,
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    payload_json: String,
    attempt_count: i32,
    claimed_at: jiff_sqlx::Timestamp,
}

/// Supervised worker draining settled turns from `memory.ingest_jobs` into `backend`.
/// Zero timed polling when idle; sleeps until local `Notify`, cross-replica wake, or next due deadline.
#[derive(Debug)]
pub struct IngestWorker {
    database: Db,
    backend: Arc<dyn MemoryBackend>,
    wake: Arc<Notify>,
    ingest_timeout: Duration,
    max_attempts: i32,
}

impl IngestWorker {
    /// Builds a worker draining `database` into `backend`, woken immediately via `wake`.
    #[must_use]
    pub const fn new(database: Db, backend: Arc<dyn MemoryBackend>, wake: Arc<Notify>) -> Self {
        Self {
            database,
            backend,
            wake,
            ingest_timeout: DEFAULT_INGEST_TIMEOUT,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
        }
    }

    /// Configures the per-job HTTP deadline for semantic extraction calls.
    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.ingest_timeout = timeout;
        self
    }

    /// Runs the zero-idle-poll claim loop with local `Notify` only until `token` is cancelled.
    pub async fn run(self, token: CancellationToken) {
        self.run_with_wake(None, token).await;
    }

    /// Runs the zero-idle-poll claim loop with an optional boot-opened
    /// [`afd_bus::Subject::MemoryIngestWake`] subscription until `token` is cancelled.
    pub async fn run_with_wake(self, mut wake_bus: Option<Subscription>, token: CancellationToken) {
        let mut wake_lost = false;
        while !token.is_cancelled() {
            let now = af_core::clock::now();
            let next_due = match self.process_once(now).await {
                Ok(processed) if processed > 0 => continue,
                Ok(_) => match self.next_due_delay(af_core::clock::now()).await {
                    Ok(delay) => {
                        delay.map(|d| tokio::time::Instant::now() + d.max(CONTENDED_RETRY_FLOOR))
                    }
                    Err(err) => Some(retry_after_db_error("memory_ingest_next_due_failed", &err)),
                },
                Err(err) => Some(retry_after_db_error("memory_ingest_worker_failed", &err)),
            };
            let sleep_until = if wake_lost {
                let cap = tokio::time::Instant::now() + DB_ERROR_RETRY;
                Some(next_due.map_or(cap, |due| due.min(cap)))
            } else {
                next_due
            };
            tokio::select! {
                biased;
                () = token.cancelled() => break,
                () = self.wake.notified() => {}
                () = pinged(&mut wake_bus, &mut wake_lost) => {}
                () = afd_bus::sleep_until_some(sleep_until) => {}
            }
        }
    }

    /// Reads the exact duration until the earliest pending backoff or claim-hold expiry deadline,
    /// or `None` when no unfinished jobs exist.
    async fn next_due_delay(&self, now: Timestamp) -> Result<Option<Duration>> {
        let mut connection = self.database.acquire().await?;
        let mut tx = connection
            .begin()
            .await
            .map_err(error::query("read next due memory ingest job"))?;
        sqlx::query(crate::sql::ASSUME_MEMORY_ROLE)
            .execute(&mut *tx)
            .await
            .map_err(error::query("read next due memory ingest job"))?;
        let delay_secs: Option<f64> = sqlx::query_scalar(sql::NEXT_DUE)
            .bind(CLAIM_HOLD.as_secs_f64())
            .bind(jiff_sqlx::ToSqlx::to_sqlx(now))
            .fetch_one(&mut *tx)
            .await
            .map_err(error::query("read next due memory ingest job"))?;
        tx.commit()
            .await
            .map_err(error::query("read next due memory ingest job"))?;
        let Some(secs) = delay_secs else {
            return Ok(None);
        };
        if secs <= 0.0 || !secs.is_finite() {
            return Ok(Some(Duration::ZERO));
        }
        Ok(Some(Duration::from_secs_f64(secs)))
    }

    /// Claims up to one batch of due jobs one at a time so each job runs under
    /// a fresh claim hold with NO database connection held, and fences completion
    /// against the exact `claimed_at` timestamp.
    ///
    /// # Errors
    /// Reports a datastore failure while claiming or recording job status.
    pub async fn process_once(&self, now: Timestamp) -> Result<usize> {
        let started = std::time::Instant::now();
        let mut processed = 0usize;
        let max_jobs = usize::try_from(BATCH_LIMIT).unwrap_or(8);
        for _ in 0..max_jobs {
            let step_now = af_core::clock::after(now, started.elapsed());
            let Some(job) = self.claim_one(step_now).await? else {
                break;
            };
            self.finish_job(job, now, started).await?;
            processed = processed.saturating_add(1);
        }
        Ok(processed)
    }

    async fn claim_one(&self, now: Timestamp) -> Result<Option<ClaimedJob>> {
        let claim_cutoff = af_core::clock::before(now, CLAIM_HOLD);
        let mut connection = self.database.acquire().await?;
        let mut tx = connection
            .begin()
            .await
            .map_err(error::query("claim memory ingest jobs"))?;
        sqlx::query(crate::sql::ASSUME_MEMORY_ROLE)
            .execute(&mut *tx)
            .await
            .map_err(error::query("claim memory ingest jobs"))?;
        let job = sqlx::query_as::<_, ClaimedJob>(sql::CLAIM)
            .bind(jiff_sqlx::ToSqlx::to_sqlx(now))
            .bind(jiff_sqlx::ToSqlx::to_sqlx(claim_cutoff))
            .bind(1_i64)
            .fetch_optional(&mut *tx)
            .await
            .map_err(error::query("claim memory ingest jobs"))?;
        tx.commit()
            .await
            .map_err(error::query("claim memory ingest jobs"))?;
        Ok(job)
    }

    async fn finish_job(
        &self,
        job: ClaimedJob,
        base_now: Timestamp,
        started: std::time::Instant,
    ) -> Result<()> {
        let turn = match ScrubbedTurn::from_persisted_json(&job.payload_json) {
            Ok(turn) => turn,
            Err(err) => {
                log_degraded("ingest_decode", &err);
                let finished_at = af_core::clock::after(base_now, started.elapsed());
                return self
                    .mark_abandoned(&job.id, job.claimed_at, err.code(), finished_at)
                    .await;
            }
        };
        let scope = MemoryScope {
            workspace_id: job.workspace_id,
            fleet_id: job.fleet_id,
            include_shared: false,
        };
        let ingest_started = std::time::Instant::now();
        let outcome = self
            .backend
            .ingest_turn(&scope, &turn, self.ingest_timeout)
            .await;
        let metric_outcome = outcome
            .as_ref()
            .map_or_else(crate::backend::BackendError::metric_outcome, |()| {
                MemoryOpOutcome::Ok
            });
        memory_metrics::ingest_observed(
            MemoryBackendKind::of(self.backend.name()),
            metric_outcome,
            ingest_started.elapsed(),
        );
        let finished_at = af_core::clock::after(base_now, started.elapsed());
        match outcome {
            Ok(()) => {
                self.mark_completed(&job.id, job.claimed_at, finished_at)
                    .await
            }
            Err(err) => {
                log_degraded("ingest", &err);
                let next_attempt = job.attempt_count.saturating_add(1);
                if err.is_retryable() && next_attempt < self.max_attempts {
                    let shift = u32::try_from(job.attempt_count.clamp(0, 6)).unwrap_or(0);
                    let delay =
                        Duration::from_secs(BASE_BACKOFF_SECS.saturating_mul(1_u64 << shift));
                    let retry_at = af_core::clock::after(finished_at, delay);
                    self.mark_retry(&job.id, job.claimed_at, err.code(), retry_at, finished_at)
                        .await
                } else {
                    self.mark_abandoned(&job.id, job.claimed_at, err.code(), finished_at)
                        .await
                }
            }
        }
    }

    async fn mark_completed(
        &self,
        job_id: &Uuid7,
        claimed_at: jiff_sqlx::Timestamp,
        now: Timestamp,
    ) -> Result<()> {
        let next_attempt_at = None;
        self.update_job(
            sql::COMPLETE,
            job_id,
            claimed_at,
            None,
            next_attempt_at,
            now,
        )
        .await
    }

    async fn mark_retry(
        &self,
        job_id: &Uuid7,
        claimed_at: jiff_sqlx::Timestamp,
        error_code: &str,
        next_attempt_at: Timestamp,
        now: Timestamp,
    ) -> Result<()> {
        self.update_job(
            sql::RETRY,
            job_id,
            claimed_at,
            Some(error_code),
            Some(next_attempt_at),
            now,
        )
        .await
    }

    async fn mark_abandoned(
        &self,
        job_id: &Uuid7,
        claimed_at: jiff_sqlx::Timestamp,
        error_code: &str,
        now: Timestamp,
    ) -> Result<()> {
        self.update_job(
            sql::ABANDON,
            job_id,
            claimed_at,
            Some(error_code),
            None,
            now,
        )
        .await
    }

    async fn update_job(
        &self,
        statement: &'static str,
        job_id: &Uuid7,
        claimed_at: jiff_sqlx::Timestamp,
        error_code: Option<&str>,
        next_attempt_at: Option<Timestamp>,
        now: Timestamp,
    ) -> Result<()> {
        let mut connection = self.database.acquire().await?;
        let mut tx = connection
            .begin()
            .await
            .map_err(error::query("update memory ingest job"))?;
        sqlx::query(crate::sql::ASSUME_MEMORY_ROLE)
            .execute(&mut *tx)
            .await
            .map_err(error::query("update memory ingest job"))?;
        let mut query = sqlx::query(statement)
            .bind(job_id)
            .bind(claimed_at)
            .bind(jiff_sqlx::ToSqlx::to_sqlx(now));
        if let Some(code) = error_code {
            query = query.bind(code);
        }
        if let Some(next_at) = next_attempt_at {
            query = query.bind(jiff_sqlx::ToSqlx::to_sqlx(next_at));
        }
        query
            .execute(&mut *tx)
            .await
            .map_err(error::query("update memory ingest job"))?;
        tx.commit()
            .await
            .map_err(error::query("update memory ingest job"))?;
        Ok(())
    }
}

fn retry_after_db_error(event: &'static str, err: &crate::Error) -> tokio::time::Instant {
    let af_core::error_code::Logged { error_code, reason } =
        af_core::error_code::Coded::logged(err);
    tracing::warn!(error_code, reason, event);
    tokio::time::Instant::now() + DB_ERROR_RETRY
}

async fn pinged(wake: &mut Option<Subscription>, wake_lost: &mut bool) {
    let Some(subscription) = wake.as_mut() else {
        return std::future::pending().await;
    };
    if let Err(failure) = subscription.recv().await {
        let error_code = failure.code().as_str();
        let reason = failure.reason();
        let event = "memory_ingest_wake_closed";
        tracing::warn!(error_code, reason, event);
        *wake = None;
        *wake_lost = true;
    }
}

#[cfg(test)]
#[path = "worker_tests.rs"]
mod tests;
