//! Claiming due rows, probing idle deadlines, and pass outcome types for [`IngestWorker`].

use std::time::Duration;

use af_core::id::Uuid7;
use af_observability::producers::memory as memory_metrics;
use jiff::Timestamp;
use sqlx::SqlSafeStr as _;

use super::IngestWorker;
use crate::backend::INGEST_CALLS;
use crate::error::{self, Result};
use crate::ingest::sql;

/// What a claim is held for beyond its provider calls: the reads and writes
/// around them, each of which the login's statement timeout ends after 5 s.
const CLAIM_MARGIN: Duration = Duration::from_mins(1);

#[derive(Debug, sqlx::FromRow)]
pub(super) struct ClaimedJob {
    pub(super) id: Uuid7,
    pub(super) fleet_id: Uuid7,
    pub(super) workspace_id: Uuid7,
    pub(super) payload_json: String,
    pub(super) attempt_count: i32,
    pub(super) claimed_at: jiff_sqlx::Timestamp,
    /// When the turn settled and was queued.
    pub(super) created_at: jiff_sqlx::Timestamp,
}

/// Result of the combined idle probe over `memory.ingest_jobs`.
#[derive(Debug, Clone, Copy, sqlx::FromRow)]
pub(super) struct IdleProbe {
    delay_secs: Option<f64>,
    unsaved_count: i64,
}

/// Next due job claimed from the queue, or the folded idle probe when none is due.
#[derive(Debug)]
pub(super) enum ClaimedOrIdle {
    Job(ClaimedJob),
    Idle(IdleProbe),
}

/// How one pass over the queue ended.
#[derive(Debug, Clone, Copy)]
pub(super) enum PassEnd {
    /// Cancellation stopped the pass.
    Stopped,
    /// How long to leave the provider alone, when it ended the pass.
    Held(Duration),
    /// One full batch ran; more work may already be due.
    BatchFull,
    /// No due job remained; carries the folded idle probe.
    Idle(IdleProbe),
}

/// What one pass over the queue did.
#[derive(Debug, Clone, Copy)]
pub(super) struct Pass {
    pub(super) processed: usize,
    pub(super) end: PassEnd,
}

/// What finishing one claimed job produced for the drain loop.
#[derive(Debug)]
pub(super) struct JobOutcome {
    /// How long to leave the provider alone, when it ended the pass.
    pub(super) held: Option<Duration>,
    /// Next claimed job or folded idle probe fetched inside the completion tx.
    pub(super) next: Option<ClaimedOrIdle>,
}

impl IngestWorker {
    /// How long a claimed turn is this worker's alone: until every provider call
    /// about it could have run to its deadline and been written down. A shorter
    /// hold would let another replica take the turn, and pay for it, twice.
    const fn claim_hold(&self) -> Duration {
        self.ingest_timeout
            .saturating_mul(INGEST_CALLS)
            .saturating_add(CLAIM_MARGIN)
    }

    pub(super) async fn begin_job_tx(
        &self,
        context: &'static str,
    ) -> Result<sqlx::Transaction<'static, sqlx::Postgres>> {
        let connection = self.database.acquire().await?;
        sqlx::Transaction::begin(
            connection,
            Some(crate::sql::BEGIN_MEMORY_ROLE.into_sql_str()),
        )
        .await
        .map_err(error::query(context))
    }

    /// Claims one due job on `connection`, or reads the earliest pending
    /// deadline and unsaved failure count in the same transaction when none is
    /// due.
    pub(super) async fn claim_or_probe_on(
        &self,
        connection: &mut sqlx::PgConnection,
        now: Timestamp,
        context: &'static str,
    ) -> Result<ClaimedOrIdle> {
        let claim_cutoff = af_core::clock::before(now, self.claim_hold());
        let job = sqlx::query_as::<_, ClaimedJob>(sql::CLAIM)
            .bind(jiff_sqlx::ToSqlx::to_sqlx(now))
            .bind(jiff_sqlx::ToSqlx::to_sqlx(claim_cutoff))
            .bind(1_i64)
            .fetch_optional(&mut *connection)
            .await
            .map_err(error::query(context))?;
        if let Some(job) = job {
            return Ok(ClaimedOrIdle::Job(job));
        }
        let probe = sqlx::query_as::<_, IdleProbe>(sql::NEXT_DUE)
            .bind(self.claim_hold().as_secs_f64())
            .bind(jiff_sqlx::ToSqlx::to_sqlx(now))
            .fetch_one(connection)
            .await
            .map_err(error::query(context))?;
        Ok(ClaimedOrIdle::Idle(probe))
    }

    pub(super) async fn claim_or_probe(&self, now: Timestamp) -> Result<ClaimedOrIdle> {
        const CONTEXT: &str = "claim memory ingest jobs";
        let mut tx = self.begin_job_tx(CONTEXT).await?;
        let outcome = self.claim_or_probe_on(&mut tx, now, CONTEXT).await?;
        tx.commit().await.map_err(error::query(CONTEXT))?;
        Ok(outcome)
    }
}

pub(super) fn record_idle_probe(probe: IdleProbe) -> Option<Duration> {
    let waiting = u64::try_from(probe.unsaved_count).unwrap_or_default();
    memory_metrics::unsaved_turns(Some(waiting));
    delay_from_secs(probe.delay_secs)
}

pub(super) fn delay_from_secs(delay_secs: Option<f64>) -> Option<Duration> {
    let secs = delay_secs?;
    if secs <= 0.0 || !secs.is_finite() {
        return Some(Duration::ZERO);
    }
    Some(Duration::from_secs_f64(secs))
}
