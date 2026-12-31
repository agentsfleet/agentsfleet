//! Single-statement `FOR NO KEY UPDATE SKIP LOCKED` lane claim over `loops.threads`.

use af_core::id::Uuid7;
use af_observability::metrics::label::fleet::ParkedAssignment;
use af_observability::producers;
use sqlx::Connection as _;

use super::ledger::CONTEXT;
use super::row::{ClaimRow, HeadTurn};
use crate::error::{Result, query};
use crate::run::envelope::Acquired;
use crate::run::runner_runs;
use crate::run::sql::{self, queue};
use crate::run::store::Runs;

/// What `claim_ready_lane` observed in one statement.
pub(super) enum ClaimOutcome {
    /// A ready lane was atomically claimed and opened.
    Claimed(Box<Acquired>),
    /// `loops.active_turns` held zero rows in the same snapshot, so the
    /// fallback candidate scan can be skipped.
    EmptyQueue,
    /// No ready lane was claimed, but `loops.active_turns` was non-empty
    /// (for example a lapsed run whose `ready_at` is `NULL`), so the fallback
    /// candidate scan must run.
    Fallback,
}

impl Runs {
    /// Claims one disjoint ready lane via `idx_threads_ready_schedule` (`FOR NO KEY UPDATE SKIP LOCKED`)
    /// in a single transaction with zero candidate collisions across concurrent assigners.
    ///
    /// Keeps an explicit transaction so a client-side `FromRow` decode failure
    /// rolls back both the thread fence and the turn update before commit.
    pub(super) async fn claim_ready_lane(
        &self,
        connection: &mut sqlx::PgConnection,
        runner: &Uuid7,
        parked: &[&Uuid7],
        hint: Option<&Uuid7>,
    ) -> Result<ClaimOutcome> {
        let runtime_line_id = self.entropy().uuid7(af_core::clock::now())?;
        let mut transaction = connection.begin().await.map_err(query(CONTEXT))?;
        let row: Option<ClaimRow> = sqlx::query_as(queue::CLAIM_READY_LANE)
            .bind(runner)
            .bind(sql::FLEET_STATUS_ACTIVE)
            .bind(self.clock().ttl())
            .bind(self.clock().offline_after())
            .bind(sql::RUNNER_STATUS_ACTIVE)
            .bind(sql::RUN_STATUS_ACTIVE)
            .bind(sql::RUN_STATUS_EXPIRED)
            .bind(af_wire::durable_task::CAPABILITY)
            .bind(af_wire::durable_task::DurableTaskState::Ready.as_str())
            .bind(af_wire::durable_task::DurableTaskState::Running.as_str())
            .bind(af_core::turn::status::RECEIVED)
            .bind(self.checkpoint_resume_enabled())
            .bind(afd_turns::Producer::QuestionAnswer.as_str())
            .bind(afd_billing::nanos::MS_PER_SEC)
            .bind(afd_billing::RUN_NANOS_PER_SEC)
            .bind(af_wire::usage::LineKind::Runtime.as_str())
            .bind(i64::from(u32::MAX))
            .bind(&runtime_line_id)
            .bind(self.active_connection())
            .bind(parked)
            .bind(hint)
            .bind(af_core::lane::lane_type::CHAT)
            .bind(af_core::lane::lane_type::TASK)
            .bind(self.claim_status())
            .bind(af_core::lane::status::CANCELLED)
            .bind(afd_turns::Producer::SlackMention.as_str())
            .bind(afd_app::Provider::Slack.id())
            .bind(afd_app::slack::PERSON_ACTOR_PATTERN)
            .bind(afd_app::slack::PERSON_ACTOR_SEPARATOR)
            .bind(self.stream_revision())
            .fetch_optional(&mut *transaction)
            .await
            .map_err(query(CONTEXT))?;
        let Some(ClaimRow::Claimed(head)) = row else {
            // `won_lane` is gated on `EXISTS (SELECT 1 FROM locked)`, so a non-claim
            // answer wrote nothing; committing avoids needless rollback churn.
            transaction.commit().await.map_err(query(CONTEXT))?;
            return Ok(if matches!(row, Some(ClaimRow::EmptyQueue)) {
                ClaimOutcome::EmptyQueue
            } else {
                ClaimOutcome::Fallback
            });
        };
        let acquired = commit_head_turn(transaction, *head, runner).await?;
        Ok(ClaimOutcome::Claimed(Box::new(acquired)))
    }
}

pub(super) async fn commit_head_turn(
    transaction: sqlx::Transaction<'_, sqlx::Postgres>,
    row: HeadTurn,
    runner: &Uuid7,
) -> Result<Acquired> {
    let displaced_park = row.parked && row.keeper.as_ref() != Some(runner);
    let expired = row.expired_runner_id.clone();
    let fleet = row.fleet_id.clone();
    let acquired = row.acquired(&fleet, runner);
    transaction.commit().await.map_err(query(CONTEXT))?;
    let row_kind = if acquired.durable_task_id.is_some() {
        "task"
    } else {
        "fleet"
    };
    let (event, fleet_id, durable_task_id, fencing_token) = (
        "thread_fence_assigned",
        fleet.as_str(),
        acquired.durable_task_id.as_ref().map(Uuid7::as_str),
        acquired.fence.as_i64(),
    );
    tracing::info!(event, fleet_id, row_kind, durable_task_id, fencing_token);
    if let Some(expired) = &expired {
        runner_runs::expired(expired);
    }
    if displaced_park {
        producers::fleet::park::assigned(ParkedAssignment::OtherAfterLapse);
    }
    Ok(acquired)
}
