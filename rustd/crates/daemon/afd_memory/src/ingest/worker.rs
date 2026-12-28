//! Background worker draining `memory.ingest_jobs` into a [`MemoryBackend`].
//!
//! Mirrors `afd_outbound::worker`: claims pending rows with `FOR UPDATE SKIP LOCKED`,
//! releases the Postgres connection BEFORE making any vendor HTTP call, and marks
//! each job completed, put back to retry, or abandoned when no retry could help.

use std::sync::Arc;
use std::time::Duration;

use af_observability::metrics::label::memory::{
    MemoryBackendKind, MemoryOpOutcome, MemoryOperation,
};
use af_observability::producers::memory as memory_metrics;
use afd_bus::Subscription;
use afd_db::Db;
use jiff::Timestamp;
use tokio::sync::Notify;
use tokio_util::sync::CancellationToken;

#[cfg(test)]
use self::claim::delay_from_secs;
use self::claim::{ClaimedJob, ClaimedOrIdle, JobOutcome, Pass, PassEnd, record_idle_probe};
use crate::backend::{BackendError, MemoryBackend, MemoryScope, log_degraded};
use crate::error::Result;

#[path = "worker_claim.rs"]
mod claim;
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
            let next_due = match self.drain(now, &token).await {
                Ok(Pass {
                    end: PassEnd::Stopped,
                    ..
                }) => break,
                Ok(Pass {
                    end: PassEnd::Held(wait),
                    ..
                }) => {
                    self.observe_unsaved().await;
                    Some(tokio::time::Instant::now() + wait)
                }
                Ok(Pass {
                    end: PassEnd::BatchFull,
                    ..
                }) => {
                    self.observe_unsaved().await;
                    continue;
                }
                Ok(Pass {
                    end: PassEnd::Idle(probe),
                    ..
                }) => record_idle_probe(probe)
                    .map(|d| tokio::time::Instant::now() + d.max(CONTENDED_RETRY_FLOOR)),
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

    /// Claims up to one batch of due jobs one at a time so each job runs under
    /// a fresh claim hold with NO database connection held, and fences completion
    /// against the exact `claimed_at` timestamp.
    ///
    /// # Errors
    /// Reports a datastore failure while claiming or recording job status.
    pub async fn process_once(&self, now: Timestamp) -> Result<usize> {
        let pass = self.drain(now, &CancellationToken::new()).await;
        match &pass {
            Ok(Pass {
                end: PassEnd::Idle(probe),
                ..
            }) => {
                let _ = record_idle_probe(*probe);
            }
            _ => self.observe_unsaved().await,
        }
        Ok(pass?.processed)
    }

    async fn drain(&self, now: Timestamp, stop: &CancellationToken) -> Result<Pass> {
        let started = std::time::Instant::now();
        let mut processed = 0_usize;
        let mut next_job: Option<ClaimedJob> = None;
        while processed < BATCH_LIMIT {
            if stop.is_cancelled() {
                if let Some(job) = next_job.take() {
                    let release_at = af_core::clock::after(now, started.elapsed());
                    self.release_unused_claim(&job, release_at).await;
                }
                return Ok(Pass {
                    processed,
                    end: PassEnd::Stopped,
                });
            }
            let job = if let Some(job) = next_job.take() {
                job
            } else {
                let step_now = af_core::clock::after(now, started.elapsed());
                match self.claim_or_probe(step_now).await? {
                    ClaimedOrIdle::Job(job) => job,
                    ClaimedOrIdle::Idle(probe) => {
                        return Ok(Pass {
                            processed,
                            end: PassEnd::Idle(probe),
                        });
                    }
                }
            };
            let has_batch_room = processed + 1 < BATCH_LIMIT;
            let outcome = self
                .finish_job(job, now, started, has_batch_room, stop)
                .await?;
            processed = processed.saturating_add(1);
            if let Some(wait) = outcome.held {
                return Ok(Pass {
                    processed,
                    end: PassEnd::Held(wait),
                });
            }
            match outcome.next {
                Some(ClaimedOrIdle::Job(job)) => next_job = Some(job),
                Some(ClaimedOrIdle::Idle(probe)) => {
                    return Ok(Pass {
                        processed,
                        end: PassEnd::Idle(probe),
                    });
                }
                None => {}
            }
        }
        Ok(Pass {
            processed,
            end: PassEnd::BatchFull,
        })
    }

    /// Runs `job` and records what became of it, answering how long to leave the
    /// provider alone when it turned the key away and any next job or idle
    /// probe fetched inside the completion transaction.
    async fn finish_job(
        &self,
        job: ClaimedJob,
        base_now: Timestamp,
        started: std::time::Instant,
        has_batch_room: bool,
        stop: &CancellationToken,
    ) -> Result<JobOutcome> {
        let read_at = af_core::clock::after(base_now, started.elapsed());
        let Some(turn) = self.turn_of(&job, read_at).await? else {
            return Ok(JobOutcome {
                held: None,
                next: None,
            });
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
            let held = self.settle_failed(&job, held, finished_at).await?;
            return Ok(JobOutcome { held, next: None });
        }
        let elapsed = ingest_started.elapsed();
        let fetch_next = has_batch_room && !stop.is_cancelled();
        self.record_ingest_outcome(&job, outcome, finished_at, elapsed, fetch_next)
            .await
    }

    async fn record_ingest_outcome(
        &self,
        job: &ClaimedJob,
        outcome: Result<(), BackendError>,
        finished_at: Timestamp,
        elapsed: Duration,
        fetch_next: bool,
    ) -> Result<JobOutcome> {
        match outcome {
            Ok(()) => {
                let (saved, next) = self.complete_and_next(job, finished_at, fetch_next).await?;
                // A superseded claim can neither save the turn nor clear a failure alert.
                if saved {
                    memory_metrics::ingest_observed(
                        MemoryBackendKind::of(self.backend.name()),
                        MemoryOpOutcome::Ok,
                        elapsed,
                    );
                    marks::tried(true, finished_at);
                }
                Ok(JobOutcome { held: None, next })
            }
            Err(err) => {
                memory_metrics::ingest_observed(
                    MemoryBackendKind::of(self.backend.name()),
                    err.metric_outcome(),
                    elapsed,
                );
                // A reply that ends this one turn says nothing of the next save.
                if !err.is_final() {
                    marks::tried(false, finished_at);
                }
                log_degraded(MemoryOperation::Ingest, &err);
                let held = self.settle_failed(job, &err, finished_at).await?;
                Ok(JobOutcome { held, next: None })
            }
        }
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
