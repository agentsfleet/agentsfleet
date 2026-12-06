//! Financial settlement survives a refused or stale semantic disposition.

use super::{DurableTaskSettlement, PreparedReport, evidence};
use crate::{
    Result,
    durable_task::{
        DurableTaskScope,
        stop_report::{STATE_QUESTION, StopReport},
        waits,
    },
    error::query,
};
use af_core::id::Uuid7;
use af_wire::durable_task::{DurableTaskDisposition, DurableTaskEffectState, DurableTaskState};
use sqlx::{Connection as _, PgConnection};

/// Outcome of settling a task run's semantic disposition.
#[derive(Debug, Default)]
pub(crate) struct SettledTask {
    pub notice: Option<&'static str>,
    pub stop_report: Option<StopReport>,
}

#[derive(sqlx::FromRow)]
pub(super) struct Current {
    pub(super) durable_task_id: Uuid7,
    fleet_id: Uuid7,
    workspace_id: Uuid7,
    title: String,
    reply_provider: Option<String>,
    reply_address: Option<String>,
    status: String,
    pub(super) generation: i64,
    pub(super) stop_generation: i64,
    durable_task_generation: Option<i64>,
    durable_task_stop_generation: Option<i64>,
    goal_digest: String,
    pub(super) covered_input_sequence: i64,
    input_sequence: i64,
    effect_cursor: i64,
    pub(super) confirmed_effect_watermark: i64,
    pub(super) checkpoint_id: Option<Uuid7>,
    within_limits: bool,
    pub(super) effects_resolved: bool,
    can_resume: bool,
}

/// A notice replaces an unverified completion claim in both history and delivery.
pub(crate) async fn apply(
    connection: &mut PgConnection,
    run: &Uuid7,
    runner: &Uuid7,
    settlement: Option<DurableTaskSettlement<'_>>,
    waiting_question: bool,
    answer_text: &str,
) -> Result<SettledTask> {
    let current: Option<Current> = sqlx::query_as(include_str!("row.sql"))
        .bind(run)
        .bind(runner)
        .bind(DurableTaskEffectState::Confirmed.as_str())
        .bind(DurableTaskEffectState::Refused.as_str())
        .fetch_optional(&mut *connection)
        .await
        .map_err(query("read final native task authority after accounting"))?;
    let Some(current) = current else {
        return Ok(SettledTask::default());
    };
    if current.durable_task_generation != Some(current.generation)
        || current.durable_task_stop_generation != Some(current.stop_generation)
        || current.status != DurableTaskState::Running.as_str()
    {
        return Ok(SettledTask {
            notice: Some(STALE),
            stop_report: None,
        });
    }
    let Some(settlement) = settlement else {
        return settle_missing(connection, &current, waiting_question, answer_text).await;
    };
    if !current.within_limits {
        return stop_with(
            connection,
            &current,
            DurableTaskState::Exhausted,
            Some("cumulative_limit_reached"),
            DurableTaskState::Exhausted.as_str(),
            Some(LIMIT),
            Some(LIMIT),
        )
        .await;
    }
    if !current.matches_snapshot(&settlement) {
        return stop_with(
            connection,
            &current,
            DurableTaskState::Blocked,
            Some("goal_evidence_changed"),
            DurableTaskState::Blocked.as_str(),
            Some(UNVERIFIED),
            Some(UNVERIFIED),
        )
        .await;
    }
    if current.input_sequence > current.covered_input_sequence {
        return settle_unread_input(connection, &current, settlement).await;
    }
    if !current.can_resume
        && matches!(
            settlement.plan.input.disposition,
            DurableTaskDisposition::Continue | DurableTaskDisposition::Waiting
        )
    {
        return stop_with(
            connection,
            &current,
            DurableTaskState::Exhausted,
            Some("run_limit_reached"),
            DurableTaskState::Exhausted.as_str(),
            Some(LIMIT),
            Some(LIMIT),
        )
        .await;
    }
    // A Ready verdict comes only from a disposition that prepared its
    // continuation turn; without one the task is blocked rather than stranded.
    let decided = evidence::decide(connection, &current, &settlement)
        .await?
        .filter(|(state, _)| *state != DurableTaskState::Ready || settlement.turn.is_some());
    let Some((state, reason)) = decided else {
        return stop_with(
            connection,
            &current,
            DurableTaskState::Blocked,
            Some("recovery_or_completion_unverified"),
            DurableTaskState::Blocked.as_str(),
            Some(UNVERIFIED),
            Some(UNVERIFIED),
        )
        .await;
    };
    if state == DurableTaskState::Ready
        && let Some(turn) = settlement.turn
    {
        return continue_ready(connection, &current, settlement.plan, turn, reason).await;
    }
    transition(connection, &current, state, reason).await?;
    // Only a WAIT and a published task's stop read the head. Either waits on
    // it while it is open there: its next finished check wakes the task once.
    if let Some((status, target)) = settlement.plan.open_at_head() {
        waits::arm(connection, &current.durable_task_id, target, status).await?;
    }
    Ok(SettledTask {
        notice: None,
        stop_report: report_for(&current, state, reason, waiting_question, answer_text),
    })
}

async fn settle_unread_input(
    connection: &mut PgConnection,
    current: &Current,
    settlement: DurableTaskSettlement<'_>,
) -> Result<SettledTask> {
    if !current.can_resume {
        return stop_with(
            connection,
            current,
            DurableTaskState::Exhausted,
            Some("run_limit_reached"),
            DurableTaskState::Exhausted.as_str(),
            Some(LIMIT),
            Some(LIMIT),
        )
        .await;
    }
    let Some(turn) = settlement.turn else {
        return stop_with(
            connection,
            current,
            DurableTaskState::Blocked,
            Some("continuation_unavailable"),
            DurableTaskState::Blocked.as_str(),
            Some(UNVERIFIED),
            Some(UNVERIFIED),
        )
        .await;
    };
    continue_ready(
        connection,
        current,
        settlement.plan,
        turn,
        Some("unread_input"),
    )
    .await
}

async fn settle_missing(
    connection: &mut PgConnection,
    current: &Current,
    waiting_question: bool,
    answer_text: &str,
) -> Result<SettledTask> {
    let (reason, state, notice, summary) = if waiting_question {
        ("question", STATE_QUESTION, None, answer_text)
    } else {
        (
            "completion_unverified",
            DurableTaskState::Blocked.as_str(),
            Some(UNVERIFIED),
            UNVERIFIED,
        )
    };
    stop_with(
        connection,
        current,
        DurableTaskState::Blocked,
        Some(reason),
        state,
        notice,
        Some(summary),
    )
    .await
}

fn report_for(
    current: &Current,
    state: DurableTaskState,
    reason: Option<&str>,
    waiting_question: bool,
    answer_text: &str,
) -> Option<StopReport> {
    let label = match state {
        DurableTaskState::Done => DurableTaskState::Done.as_str(),
        DurableTaskState::Blocked => {
            if waiting_question {
                STATE_QUESTION
            } else {
                DurableTaskState::Blocked.as_str()
            }
        }
        DurableTaskState::Exhausted => DurableTaskState::Exhausted.as_str(),
        DurableTaskState::Waiting
        | DurableTaskState::Ready
        | DurableTaskState::Running
        | DurableTaskState::Paused
        | DurableTaskState::Cancelled => return None,
    };
    Some(current.stop_report(label, reason, Some(answer_text)))
}

impl Current {
    fn matches_snapshot(&self, settlement: &DurableTaskSettlement<'_>) -> bool {
        let old = &settlement.plan.snapshot.context;
        self.within_limits
            && self.durable_task_id == old.durable_task_id
            && u64::try_from(self.generation).ok() == Some(old.generation)
            && u64::try_from(self.stop_generation).ok() == Some(old.stop_generation)
            && self.goal_digest == old.goal_digest
            && self.effect_cursor.unsigned_abs() == old.effect_cursor
            && self.confirmed_effect_watermark.unsigned_abs() == old.confirmed_effect_watermark
            && self.covered_input_sequence.unsigned_abs() == old.covered_input_sequence
    }

    fn stop_report(
        &self,
        state: &'static str,
        reason: Option<&str>,
        summary: Option<&str>,
    ) -> StopReport {
        StopReport {
            scope: DurableTaskScope {
                workspace_id: self.workspace_id.clone(),
                fleet_id: self.fleet_id.clone(),
            },
            durable_task_id: self.durable_task_id.clone(),
            title: self.title.clone(),
            generation: u64::try_from(self.generation.saturating_add(1)).unwrap_or(u64::MAX),
            state,
            reason: reason.map(str::to_owned),
            summary: summary.map(str::to_owned),
            reply_provider: self.reply_provider.clone(),
            reply_address: self.reply_address.clone(),
        }
    }
}

async fn stop_with(
    connection: &mut PgConnection,
    current: &Current,
    state: DurableTaskState,
    reason: Option<&str>,
    report_state: &'static str,
    notice: Option<&'static str>,
    summary: Option<&str>,
) -> Result<SettledTask> {
    transition(connection, current, state, reason).await?;
    Ok(SettledTask {
        notice,
        stop_report: Some(current.stop_report(report_state, reason, summary)),
    })
}

async fn transition(
    connection: &mut PgConnection,
    current: &Current,
    state: DurableTaskState,
    reason: Option<&str>,
) -> Result<()> {
    sqlx::query(include_str!("sql/transition.sql"))
        .bind(&current.durable_task_id)
        .bind(state.as_str())
        .bind(state.is_terminal())
        .bind(afd_turns::Producer::DurableTaskContinuation.as_str())
        .execute(&mut *connection)
        .await
        .map_err(query("commit task state before releasing ordinary run"))?;
    tracing::info!(
        event = "dt_transition",
        durable_task_id = current.durable_task_id.as_str(),
        state = state.as_str(),
        reason
    );
    Ok(())
}

const STALE: &str =
    "This task changed while the run was finishing. Its current state is preserved.";
const UNVERIFIED: &str =
    "Work is blocked because its completion or recovery evidence could not be verified.";
const LIMIT: &str = "Work stopped at the task limit. No further execution was admitted.";

async fn continue_ready(
    connection: &mut PgConnection,
    current: &Current,
    plan: &PreparedReport,
    turn: afd_turns::PreparedTurn<'_>,
    reason: Option<&str>,
) -> Result<SettledTask> {
    let mut savepoint = connection
        .begin()
        .await
        .map_err(query("begin task continuation savepoint"))?;
    let admitted = match plan.tasks.turns.stage(&mut savepoint, turn).await {
        Ok(admitted) => admitted,
        Err(fault) if fault.is_over_capacity() => {
            savepoint.rollback().await.map_err(query(
                "roll back refused continuation without discarding measured usage",
            ))?;
            tracing::warn!(event = "dt_continuation_refused", durable_task_id = current.durable_task_id.as_str(), error_code = %fault.code());
            return stop_with(
                connection,
                current,
                DurableTaskState::Blocked,
                Some("continuation_unavailable"),
                DurableTaskState::Blocked.as_str(),
                Some(UNVERIFIED),
                Some(UNVERIFIED),
            )
            .await;
        }
        Err(fault) => return Err(fault.into()),
    };
    transition(&mut savepoint, current, DurableTaskState::Ready, reason).await?;
    sqlx::query(crate::durable_task::sql::BIND_TURN)
        .bind(&current.durable_task_id)
        .bind(&admitted.stored.id)
        .execute(&mut *savepoint)
        .await
        .map_err(query("bind continuation before report releases its thread"))?;
    savepoint
        .commit()
        .await
        .map_err(query("commit staged task continuation"))?;
    Ok(SettledTask::default())
}
