//! What becomes of a claimed job: each write is fenced by its claim.

use std::time::Duration;

use af_core::id::Uuid7;
use jiff::Timestamp;
use sqlx::Acquire as _;

use super::{ClaimedJob, IngestWorker};
use crate::backend::BackendError;
use crate::error::{self, Result};
use crate::ingest::sql;

/// The first wait between two tries of one job.
const FIRST_BACKOFF: Duration = Duration::from_secs(2);

/// The wait after a job's `attempts` failures: each doubles the last, with no
/// end. A job is so tried again within twice the time its provider was down,
/// and an outage of a month costs it about twenty tries.
fn backoff(attempts: i32) -> Duration {
    let doublings = u32::try_from(attempts).unwrap_or(0);
    FIRST_BACKOFF.saturating_mul(2_u32.saturating_pow(doublings))
}

impl IngestWorker {
    /// Puts `job` where `failure` says it belongs: back for when its provider
    /// may be asked again, back after a growing wait, or given up on, which
    /// only a failure no retry can change earns. Answers how long to leave the
    /// provider alone, when its account has no credit.
    pub(super) async fn settle_failed(
        &self,
        job: &ClaimedJob,
        failure: &BackendError,
        now: Timestamp,
    ) -> Result<Option<Duration>> {
        let (id, claimed_at, code) = (&job.id, job.claimed_at, failure.code());
        if let Some(wait) = failure.quota_wait() {
            let next = af_core::clock::after(now, wait);
            self.postpone(id, claimed_at, code, next, now).await?;
            return Ok(Some(wait));
        }
        if !failure.is_retryable() {
            self.mark_abandoned(id, claimed_at, code, now).await?;
            return Ok(None);
        }
        let next = af_core::clock::after(now, backoff(job.attempt_count));
        self.mark_retry(id, claimed_at, code, next, now).await?;
        Ok(None)
    }

    pub(super) async fn mark_completed(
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

    /// Puts a job back until the provider may be asked again, spending none of
    /// its attempts: an account with no credit says nothing about the turn.
    async fn postpone(
        &self,
        job_id: &Uuid7,
        claimed_at: jiff_sqlx::Timestamp,
        error_code: &str,
        next_attempt_at: Timestamp,
        now: Timestamp,
    ) -> Result<()> {
        self.update_job(
            sql::POSTPONE,
            job_id,
            claimed_at,
            Some(error_code),
            Some(next_attempt_at),
            now,
        )
        .await
    }

    pub(super) async fn mark_abandoned(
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

#[cfg(test)]
mod tests {
    use super::*;

    // Value: protects=a turn settled during a long outage is still saved after
    // it; fails_when=the wait stops growing, so a turn that can never be saved
    // is paid for every few minutes; seam=the wait each failed try is given.
    #[test]
    fn each_failure_doubles_the_wait_without_end() {
        let waits: Vec<_> = (0..4).map(|tries| backoff(tries).as_secs()).collect();
        assert_eq!(waits, [2, 4, 8, 16]);
        assert_eq!(backoff(20), Duration::from_secs(2 << 20));
        assert_eq!(backoff(-1), FIRST_BACKOFF, "no attempt was ever counted");
    }
}
