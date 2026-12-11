//! Background worker draining `memory.ingest_jobs` into a [`MemoryBackend`].
//!
//! Mirrors `afd_outbound::worker`: claims pending rows with `FOR UPDATE SKIP LOCKED`,
//! releases the Postgres connection BEFORE making any vendor HTTP call, and marks
//! each job completed, retried with bounded backoff, or abandoned.

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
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
const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(2);
const CLAIM_LEASE: Duration = Duration::from_secs(60);
const BASE_BACKOFF_SECS: u64 = 2;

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
#[derive(Debug)]
pub struct IngestWorker {
    database: Db,
    backend: Arc<dyn MemoryBackend>,
    wake: Arc<Notify>,
    ingest_timeout: Duration,
    poll_interval: Duration,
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
            poll_interval: DEFAULT_POLL_INTERVAL,
            max_attempts: DEFAULT_MAX_ATTEMPTS,
        }
    }

    /// Configures the per-job HTTP deadline for semantic extraction calls.
    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.ingest_timeout = timeout;
        self
    }

    /// Runs the claim loop until `token` is cancelled.
    pub async fn run(self, token: CancellationToken) {
        while !token.is_cancelled() {
            match self.process_once(af_core::clock::now()).await {
                Ok(processed) if processed > 0 => continue,
                Ok(_) => {}
                Err(err) => {
                    let reason = err.to_string();
                    tracing::warn!(
                        reason,
                        event = "memory_ingest_worker_failed",
                        "memory ingest claim pass failed"
                    );
                }
            }
            tokio::select! {
                biased;
                () = token.cancelled() => break,
                () = self.wake.notified() => {}
                () = tokio::time::sleep(self.poll_interval) => {}
            }
        }
    }

    /// Claims up to one batch of due jobs one at a time so each job runs under
    /// a fresh lease with NO database connection held, and fences completion
    /// against the exact `claimed_at` lease timestamp.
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
            let finished_at = af_core::clock::after(now, started.elapsed());
            self.finish_job(job, finished_at).await?;
            processed = processed.saturating_add(1);
        }
        Ok(processed)
    }

    async fn claim_one(&self, now: Timestamp) -> Result<Option<ClaimedJob>> {
        let lease_cutoff = af_core::clock::before(now, CLAIM_LEASE);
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
            .bind(jiff_sqlx::ToSqlx::to_sqlx(lease_cutoff))
            .bind(1_i64)
            .fetch_optional(&mut *tx)
            .await
            .map_err(error::query("claim memory ingest jobs"))?;
        tx.commit()
            .await
            .map_err(error::query("claim memory ingest jobs"))?;
        Ok(job)
    }

    async fn finish_job(&self, job: ClaimedJob, now: Timestamp) -> Result<()> {
        let turn = match ScrubbedTurn::from_persisted_json(&job.payload_json) {
            Ok(turn) => turn,
            Err(err) => {
                log_degraded("ingest_decode", &err);
                return self
                    .mark_abandoned(&job.id, job.claimed_at, err.code(), now)
                    .await;
            }
        };
        let scope = MemoryScope {
            workspace_id: job.workspace_id,
            fleet_id: job.fleet_id,
            include_shared: false,
        };
        match self
            .backend
            .ingest_turn(&scope, &turn, self.ingest_timeout)
            .await
        {
            Ok(()) => self.mark_completed(&job.id, job.claimed_at, now).await,
            Err(err) => {
                log_degraded("ingest", &err);
                let next_attempt = job.attempt_count.saturating_add(1);
                if err.is_retryable() && next_attempt < self.max_attempts {
                    let shift = u32::try_from(job.attempt_count.clamp(0, 6)).unwrap_or(0);
                    let delay =
                        Duration::from_secs(BASE_BACKOFF_SECS.saturating_mul(1_u64 << shift));
                    let retry_at = af_core::clock::after(now, delay);
                    self.mark_retry(&job.id, job.claimed_at, err.code(), retry_at, now)
                        .await
                } else {
                    self.mark_abandoned(&job.id, job.claimed_at, err.code(), now)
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
        self.update_job(sql::COMPLETE, job_id, claimed_at, None, None, now)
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
