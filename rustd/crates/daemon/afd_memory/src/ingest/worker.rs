//! Background worker draining `memory.ingest_jobs` into a [`MemoryBackend`].
//!
//! Mirrors `afd_outbound::worker`: claims pending rows with `FOR UPDATE SKIP LOCKED`,
//! releases the Postgres connection BEFORE making any vendor HTTP call, and marks
//! each job completed, put back to retry, or abandoned when no retry could help.

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_observability::metrics::label::memory::{
    MemoryBackendKind, MemoryOpOutcome, MemoryOperation,
};
use af_observability::producers::memory as memory_metrics;
use afd_bus::Subscription;
use afd_db::Db;
use jiff::Timestamp;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

use crate::backend::{BackendError, INGEST_CALLS, MemoryBackend, MemoryScope, log_degraded};
use crate::error::{self, Result};
use crate::ingest::sql;

#[path = "worker_marks.rs"]
mod marks;

const BATCH_LIMIT: usize = 8;
/// How long one provider call about a turn may take. Nobody waits on it.
// limit: ME02
pub const DEFAULT_INGEST_TIMEOUT: Duration = Duration::from_mins(2);
/// Retry delay used ONLY after a Postgres read/write error, never when idle.
const DB_ERROR_RETRY: Duration = Duration::from_secs(5);
/// Minimum sleep floor when a zero-progress pass still sees a locked due row.
const CONTENDED_RETRY_FLOOR: Duration = Duration::from_millis(200);
/// What a claim is held for beyond its provider calls: the reads and writes
/// around them, each of which the login's statement timeout ends after 5 s.
const CLAIM_MARGIN: Duration = Duration::from_mins(1);

#[derive(Debug, sqlx::FromRow)]
struct ClaimedJob {
    id: Uuid7,
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    payload_json: String,
    attempt_count: i32,
    claimed_at: jiff_sqlx::Timestamp,
    /// When the turn settled and was queued.
    created_at: jiff_sqlx::Timestamp,
}

/// Result of the combined idle probe over `memory.ingest_jobs`.
#[derive(Debug, sqlx::FromRow)]
struct IdleProbe {
    delay_secs: Option<f64>,
    unsaved_count: i64,
}

/// What one pass over the queue did.
#[derive(Debug, Clone, Copy, Default)]
struct Pass {
    processed: usize,
    /// How long to leave the provider alone, when it ended the pass.
    held: Option<Duration>,
}

/// Supervised worker draining settled turns from `memory.ingest_jobs` into `backend`.
/// Zero timed polling when idle; sleeps until local `Notify`, cross-replica wake, or next due deadline.
#[derive(Debug)]
pub struct IngestWorker {
    database: Db,
    backend: Arc<dyn MemoryBackend>,
    wake: Arc<Notify>,
    ingest_timeout: Duration,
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
        }
    }

    /// Configures the deadline of each provider call about a turn, and with it
    /// how long a claim is held.
    #[must_use]
    pub const fn with_timeout(mut self, timeout: Duration) -> Self {
        self.ingest_timeout = timeout;
        self
    }

    /// How long a claimed turn is this worker's alone: until every provider call
    /// about it could have run to its deadline and been written down. A shorter
    /// hold would let another replica take the turn, and pay for it, twice.
    const fn claim_hold(&self) -> Duration {
        self.ingest_timeout
            .saturating_mul(INGEST_CALLS)
            .saturating_add(CLAIM_MARGIN)
    }

    /// Runs the zero-idle-poll claim loop with local `Notify` only until `token` is cancelled.
    pub async fn run(self, token: CancellationToken) {
        self.run_with_wake(None, token).await;
    }

    /// Runs the zero-idle-poll claim loop with an optional boot-opened
    /// [`afd_bus::Subject::MemoryIngestWake`] subscription until `token` is cancelled.
    pub async fn run_with_wake(self, mut wake_bus: Option<Subscription>, token: CancellationToken) {
        let mut wake_lost = false;
        let batch_limit = usize::try_from(BATCH_LIMIT).unwrap_or(8);
        while !token.is_cancelled() {
            let now = af_core::clock::now();
            let pass = self.drain(now, &token).await;
            if token.is_cancelled() {
                break;
            }
            let next_due = match pass {
                Ok(Pass {
                    held: Some(wait), ..
                }) => {
                    self.observe_unsaved().await;
                    Some(tokio::time::Instant::now() + wait)
                }
                Ok(pass) if pass.processed >= batch_limit => {
                    self.observe_unsaved().await;
                    continue;
                }
                Ok(_) => match self.probe_idle(af_core::clock::now()).await {
                    Ok(delay) => {
                        delay.map(|d| tokio::time::Instant::now() + d.max(CONTENDED_RETRY_FLOOR))
                    }
                    Err(err) => Some(retry_after_db_error("memory_ingest_next_due_failed", &err)),
                },
                Err(err) => {
                    self.observe_unsaved().await;
                    Some(retry_after_db_error("memory_ingest_worker_failed", &err))
                }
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

    async fn begin_job_tx(
        &self,
        context: &'static str,
    ) -> Result<sqlx::Transaction<'static, sqlx::Postgres>> {
        let connection = self.database.acquire().await?;
        let mut tx = sqlx::Transaction::begin(connection, None)
            .await
            .map_err(error::query(context))?;
        sqlx::query(crate::sql::ASSUME_MEMORY_ROLE)
            .execute(&mut *tx)
            .await
            .map_err(error::query(context))?;
        Ok(tx)
    }

    /// Reads the earliest pending backoff or claim-hold expiry deadline and
    /// publishes the count of waiting failed turns in one SQL round-trip.
    async fn probe_idle(&self, now: Timestamp) -> Result<Option<Duration>> {
        match self.read_idle_probe(now).await {
            Ok(probe) => {
                let waiting = u64::try_from(probe.unsaved_count).unwrap_or_default();
                memory_metrics::unsaved_turns(Some(waiting));
                Ok(delay_from_secs(probe.delay_secs))
            }
            Err(err) => {
                memory_metrics::unsaved_turns(None);
                Err(err)
            }
        }
    }

    async fn read_idle_probe(&self, now: Timestamp) -> Result<IdleProbe> {
        const CONTEXT: &str = "read next due memory ingest job";
        let mut tx = self.begin_job_tx(CONTEXT).await?;
        let probe = sqlx::query_as::<_, IdleProbe>(sql::NEXT_DUE)
            .bind(self.claim_hold().as_secs_f64())
            .bind(jiff_sqlx::ToSqlx::to_sqlx(now))
            .fetch_one(&mut *tx)
            .await
            .map_err(error::query(CONTEXT))?;
        tx.commit().await.map_err(error::query(CONTEXT))?;
        Ok(probe)
    }

    /// Claims up to one batch of due jobs one at a time so each job runs under
    /// a fresh claim hold with NO database connection held, and fences completion
    /// against the exact `claimed_at` timestamp.
    ///
    /// # Errors
    /// Reports a datastore failure while claiming or recording job status.
    pub async fn process_once(&self, now: Timestamp) -> Result<usize> {
        let pass = self.drain(now, &CancellationToken::new()).await;
        self.observe_unsaved().await;
        Ok(pass?.processed)
    }

    async fn drain(&self, now: Timestamp, stop: &CancellationToken) -> Result<Pass> {
        let started = std::time::Instant::now();
        let mut pass = Pass::default();
        for _ in 0..BATCH_LIMIT {
            if stop.is_cancelled() {
                break;
            }
            let step_now = af_core::clock::after(now, started.elapsed());
            let Some(job) = self.claim_one(step_now).await? else {
                break;
            };
            pass.held = self.finish_job(job, now, started).await?;
            pass.processed = pass.processed.saturating_add(1);
            if pass.held.is_some() || stop.is_cancelled() {
                break;
            }
        }
        Ok(pass)
    }

    async fn claim_one(&self, now: Timestamp) -> Result<Option<ClaimedJob>> {
        let claim_cutoff = af_core::clock::before(now, self.claim_hold());
        let mut tx = self.begin_job_tx("claim memory ingest jobs").await?;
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

    /// Runs `job` and records what became of it, answering how long to leave the
    /// provider alone when it turned the key away.
    async fn finish_job(
        &self,
        job: ClaimedJob,
        base_now: Timestamp,
        started: std::time::Instant,
    ) -> Result<Option<Duration>> {
        let read_at = af_core::clock::after(base_now, started.elapsed());
        let Some(turn) = self.turn_of(&job, read_at).await? else {
            return Ok(None);
        };
        let scope = MemoryScope {
            workspace_id: job.workspace_id.clone(),
            fleet_id: job.fleet_id.clone(),
            include_shared: false,
        };
        let ingest_started = std::time::Instant::now();
        let outcome = self
            .backend
            .ingest_turn(&scope, &turn, self.ingest_timeout)
            .await;
        let finished_at = af_core::clock::after(base_now, started.elapsed());
        // Nothing was sent, so there is no attempt to time or to report.
        if let Err(held @ BackendError::CoolingDown { .. }) = &outcome {
            return self.settle_failed(&job, held, finished_at).await;
        }
        let elapsed = ingest_started.elapsed();
        // A superseded claim can neither save the turn nor clear a failure alert.
        if outcome.is_ok() && !self.mark_completed(&job, finished_at).await? {
            return Ok(None);
        }
        let metric_outcome = outcome
            .as_ref()
            .map_or_else(BackendError::metric_outcome, |()| MemoryOpOutcome::Ok);
        memory_metrics::ingest_observed(
            MemoryBackendKind::of(self.backend.name()),
            metric_outcome,
            elapsed,
        );
        match outcome {
            Ok(()) => {
                marks::tried(true, finished_at);
                Ok(None)
            }
            Err(err) => {
                // A reply that ends this one turn says nothing of the next save.
                if !err.is_final() {
                    marks::tried(false, finished_at);
                }
                log_degraded(MemoryOperation::Ingest, &err);
                self.settle_failed(&job, &err, finished_at).await
            }
        }
    }
}

fn delay_from_secs(delay_secs: Option<f64>) -> Option<Duration> {
    let secs = delay_secs?;
    if secs <= 0.0 || !secs.is_finite() {
        return Some(Duration::ZERO);
    }
    Some(Duration::from_secs_f64(secs))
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
