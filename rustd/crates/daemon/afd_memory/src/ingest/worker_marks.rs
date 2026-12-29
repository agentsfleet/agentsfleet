//! What becomes of a claimed job: each write is fenced by its claim.

use std::time::Duration;

use af_core::id::Uuid7;
use af_observability::producers::memory as memory_metrics;
use jiff::Timestamp;

use af_observability::metrics::label::memory::MemoryOperation;

use super::{ClaimedJob, ClaimedOrIdle, IngestWorker};
use crate::access::Directory;
use crate::backend::{BackendError, ScrubbedTurn, log_degraded};
use crate::error::{self, Result};
use crate::ingest::sql;

/// The first wait between two tries of one job.
// limit: ME02
const FIRST_BACKOFF: Duration = Duration::from_secs(2);

/// Longest wait between two tries of one job so repeated failures never
/// snowball into multi-day blackholes.
// limit: ME02
const MAX_BACKOFF: Duration = Duration::from_mins(5);

/// The wait after a job's `attempts` failures: doubles from [`FIRST_BACKOFF`]
/// and caps at [`MAX_BACKOFF`].
fn backoff(attempts: i32) -> Duration {
    let doublings = u32::try_from(attempts).unwrap_or(0);
    FIRST_BACKOFF
        .saturating_mul(2_u32.saturating_pow(doublings))
        .min(MAX_BACKOFF)
}

/// Records that a try to save a turn ended at `at`, saved or not.
pub(super) fn tried(saved: bool, at: Timestamp) {
    memory_metrics::save_tried(saved, u64::try_from(at.as_second()).unwrap_or_default());
}

impl IngestWorker {
    /// Puts `job` where `failure` says it belongs: back for when its provider
    /// may be asked again, back after a growing wait, or given up on, which
    /// only a failure no retry can change earns. Answers how long to leave the
    /// provider alone, when it turned the key away.
    pub(super) async fn settle_failed(
        &self,
        job: &ClaimedJob,
        failure: &BackendError,
        now: Timestamp,
    ) -> Result<Option<Duration>> {
        let (id, claimed_at, code) = (&job.id, job.claimed_at, failure.code());
        if let Some(wait) = failure.hold() {
            let next = af_core::clock::after(now, wait);
            self.postpone(id, claimed_at, code, next).await?;
            return Ok(Some(wait));
        }
        if failure.is_final() {
            self.mark_abandoned(id, claimed_at, code, now).await?;
            return Ok(None);
        }
        let next = af_core::clock::after(now, backoff(job.attempt_count));
        self.mark_retry(id, claimed_at, code, next, now).await?;
        Ok(None)
    }

    /// The turn `job` carries, as it is to be saved now. None when the job was
    /// settled instead: given up on because its payload cannot be read, or put
    /// back because its fleet's grant could not be read.
    pub(super) async fn turn_of(
        &self,
        job: &ClaimedJob,
        now: Timestamp,
    ) -> Result<Option<ScrubbedTurn>> {
        let turn = match ScrubbedTurn::from_persisted_json(&job.payload_json) {
            Ok(turn) => turn,
            Err(err) => {
                log_degraded(MemoryOperation::IngestDecode, &err);
                self.mark_abandoned(&job.id, job.claimed_at, err.code(), now)
                    .await?;
                return Ok(None);
            }
        };
        let turn = turn.claimed(
            job.id.clone(),
            job.claimed_at.to_jiff(),
            job.created_at.to_jiff(),
        );
        if !turn.is_shared() {
            return Ok(Some(turn));
        }
        // Read at save time: a queued turn can outlast the grant it was queued
        // under. A grant that cannot be read is neither a yes nor a no.
        let turn = match Directory::new(self.database.clone())
            .of(&job.fleet_id)
            .await
        {
            Ok(Some(access)) if access.grants.publish => turn,
            Ok(Some(_)) => turn.kept_private(),
            Ok(None) => {
                let fleet_id = job.fleet_id.as_str();
                let event = "memory_ingest_fleet_deleted";
                tracing::debug!(fleet_id, event);
                return Ok(None);
            }
            Err(unread) => {
                let failure = BackendError::from(unread);
                tried(false, now);
                log_degraded(MemoryOperation::Ingest, &failure);
                self.settle_failed(job, &failure, now).await?;
                return Ok(None);
            }
        };
        Ok(Some(turn))
    }

    /// Publishes how many queued turns last failed to save, or withdraws the
    /// reading when they could not be counted.
    pub(super) async fn observe_unsaved(&self) {
        let waiting = match self.unsaved().await {
            Ok(turns) => Some(turns),
            Err(err) => {
                let af_core::error_code::Logged { error_code, reason } =
                    af_core::error_code::Coded::logged(&err);
                let event = "memory_ingest_unsaved_count_failed";
                tracing::warn!(error_code, reason, event);
                None
            }
        };
        memory_metrics::unsaved_turns(waiting);
    }

    async fn unsaved(&self) -> Result<u64> {
        const CONTEXT: &str = "count memory turns whose last save failed";
        let mut tx = self.begin_job_tx(CONTEXT).await?;
        let waiting: i64 = sqlx::query_scalar(sql::UNSAVED)
            .fetch_one(&mut *tx)
            .await
            .map_err(error::query(CONTEXT))?;
        tx.commit().await.map_err(error::query(CONTEXT))?;
        Ok(u64::try_from(waiting).unwrap_or_default())
    }

    /// Completes `job` and, when `fetch_next` is true, sequentially claims the
    /// next due job (or probes when idle) inside the same transaction so a
    /// `tell_forgotten` put-back from `complete.sql` is visible to `claim.sql`.
    pub(super) async fn complete_and_next(
        &self,
        job: &ClaimedJob,
        now: Timestamp,
        fetch_next: bool,
    ) -> Result<(bool, Option<ClaimedOrIdle>)> {
        const CONTEXT: &str = "complete memory ingest job";
        let mut tx = self.begin_job_tx(CONTEXT).await?;
        let saved: Option<bool> = sqlx::query_scalar(sql::COMPLETE)
            .bind(&job.id)
            .bind(job.claimed_at)
            .bind(jiff_sqlx::ToSqlx::to_sqlx(now))
            .fetch_optional(&mut *tx)
            .await
            .map_err(error::query(CONTEXT))?;
        let next = if fetch_next {
            Some(self.claim_or_probe_on(&mut tx, now, CONTEXT).await?)
        } else {
            None
        };
        tx.commit().await.map_err(error::query(CONTEXT))?;
        Ok((saved.unwrap_or(false), next))
    }

    /// Releases an unused claim fetched during `complete_and_next` when
    /// shutdown cancellation arrived before the next loop iteration started,
    /// so another replica can claim it immediately instead of waiting out the
    /// claim hold.
    pub(super) async fn release_unused_claim(&self, job: &ClaimedJob, now: Timestamp) {
        if let Err(err) = self
            .update_job(
                sql::RELEASE_CLAIM,
                &job.id,
                job.claimed_at,
                Some(now),
                None,
                None,
            )
            .await
        {
            let af_core::error_code::Logged { error_code, reason } =
                af_core::error_code::Coded::logged(&err);
            let event = "memory_ingest_release_claim_failed";
            tracing::warn!(error_code, reason, event);
        }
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
            Some(now),
            Some(error_code),
            Some(next_attempt_at),
        )
        .await
    }

    /// Puts a job back until the provider may be asked again, spending none of
    /// its attempts: a key the provider turned away says nothing about the turn.
    async fn postpone(
        &self,
        job_id: &Uuid7,
        claimed_at: jiff_sqlx::Timestamp,
        error_code: &str,
        next_attempt_at: Timestamp,
    ) -> Result<()> {
        self.update_job(
            sql::POSTPONE,
            job_id,
            claimed_at,
            None,
            Some(error_code),
            Some(next_attempt_at),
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
            Some(now),
            Some(error_code),
            None,
        )
        .await
    }

    /// Runs `statement` on the claimed job, binding after its claim each of
    /// `now`, `error_code` and `next_attempt_at` that it takes, in that order.
    async fn update_job(
        &self,
        statement: &'static str,
        job_id: &Uuid7,
        claimed_at: jiff_sqlx::Timestamp,
        now: Option<Timestamp>,
        error_code: Option<&str>,
        next_attempt_at: Option<Timestamp>,
    ) -> Result<()> {
        let mut tx = self.begin_job_tx("update memory ingest job").await?;
        let mut query = sqlx::query(statement).bind(job_id).bind(claimed_at);
        if let Some(now) = now {
            query = query.bind(jiff_sqlx::ToSqlx::to_sqlx(now));
        }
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

    // Value: protects=a turn settled during an outage retries promptly once the
    // provider recovers; fails_when=repeated failures snowball into multi-day
    // waits; seam=the wait each failed try is given.
    #[test]
    fn each_failure_doubles_the_wait_up_to_five_minutes() {
        let waits: Vec<_> = (0..4).map(|tries| backoff(tries).as_secs()).collect();
        assert_eq!(waits, [2, 4, 8, 16]);
        assert_eq!(backoff(20), MAX_BACKOFF);
        assert!(backoff(20) <= Duration::from_mins(5));
        assert_eq!(backoff(-1), FIRST_BACKOFF, "no attempt was ever counted");
    }

    #[tokio::test]
    async fn release_unused_claim_logs_warning_and_returns_on_db_error() {
        let capture = af_core::test_util::trace::Capture::install();
        let now = Timestamp::constant(1_766_000_000, 0);
        let id = afd_db::test_util::mint_id();
        let job = ClaimedJob {
            id: id.clone(),
            fleet_id: id.clone(),
            workspace_id: id,
            payload_json: "{}".to_owned(),
            attempt_count: 0,
            claimed_at: jiff_sqlx::ToSqlx::to_sqlx(now),
            created_at: jiff_sqlx::ToSqlx::to_sqlx(now),
        };
        let db = afd_db::test_util::unreachable_db();
        let store = crate::PgStore::new(db.clone(), af_crypto::entropy::Entropy::new());
        let worker = IngestWorker::new(
            db,
            std::sync::Arc::new(crate::backend::pg_text::PgTextBackend::new(store)),
            std::sync::Arc::new(tokio::sync::Notify::new()),
        );
        worker.release_unused_claim(&job, now).await;
        let logged = capture.events();
        let matched = logged
            .iter()
            .find(|event| event.field("event") == Some("memory_ingest_release_claim_failed"));
        assert!(
            matched.is_some(),
            "expected release-claim failure warning: {logged:?}"
        );
        if let Some(event) = matched {
            assert!(event.field("error_code").is_some_and(|v| !v.is_empty()));
            assert!(event.field("reason").is_some_and(|v| !v.is_empty()));
        }
    }
}
