//! Financial settlement survives a refused or stale semantic disposition.

use super::{DurableTaskSettlement, PreparedReport, evidence};
use crate::{
    Result,
    durable_task::{
        DurableTaskScope, head,
        stop_report::{STATE_QUESTION, StopReport},
        waits,
    },
    error::query,
};
use af_core::id::Uuid7;
use af_wire::durable_task::{DurableTaskDisposition, DurableTaskEffectState, DurableTaskState};
use sqlx::PgConnection;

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
    turn_id: Uuid7,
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
    pub(super) effects_resolved: bool,
    head_moved: bool,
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
    let Some(current) = read_current(connection, run, runner).await? else {
        return Ok(SettledTask::default());
    };
    if is_stale(&current) {
        return Ok(SettledTask {
            notice: Some(STALE),
            stop_report: None,
        });
    }
    let Some(settlement) = settlement else {
        return settle_missing(connection, &current, waiting_question, answer_text).await;
    };
    if is_moved_restart(&current, &settlement) {
        if let Some((expected_head, moved)) = &settlement.plan.moved_head {
            head::advance_on(connection, &current.durable_task_id, expected_head, moved).await?;
        }
        return settle_ready(connection, &current, settlement, "head_moved").await;
    }
    if !current.matches_snapshot(&settlement) {
        return stop_blocked(connection, &current, "goal_evidence_changed").await;
    }
    settle_with_evidence(
        connection,
        &current,
        settlement,
        waiting_question,
        answer_text,
    )
    .await
}

async fn read_current(
    connection: &mut PgConnection,
    run: &Uuid7,
    runner: &Uuid7,
) -> Result<Option<Current>> {
    sqlx::query_as(include_str!("row.sql"))
        .bind(run)
        .bind(runner)
        .bind(DurableTaskEffectState::Confirmed.as_str())
        .bind(DurableTaskEffectState::Refused.as_str())
        .fetch_optional(&mut *connection)
        .await
        .map_err(query("read final native task authority after accounting"))
}

fn is_stale(current: &Current) -> bool {
    current.durable_task_generation != Some(current.generation)
        || current.durable_task_stop_generation != Some(current.stop_generation)
        || current.status != DurableTaskState::Running.as_str()
}

fn is_moved_restart(current: &Current, settlement: &DurableTaskSettlement<'_>) -> bool {
    settlement.plan.restart_on_moved_head
        || (current.head_moved
            && settlement
                .plan
                .input
                .as_ref()
                .is_none_or(|input| input.disposition != DurableTaskDisposition::Complete))
}

async fn settle_with_evidence(
    connection: &mut PgConnection,
    current: &Current,
    settlement: DurableTaskSettlement<'_>,
    waiting_question: bool,
    answer_text: &str,
) -> Result<SettledTask> {
    if current.input_sequence > current.covered_input_sequence {
        return settle_ready(connection, current, settlement, "unread_input").await;
    }
    let decided = evidence::decide(connection, current, &settlement)
        .await?
        .filter(|(state, _)| *state != DurableTaskState::Ready || settlement.turn.is_some());
    let Some((state, reason)) = decided else {
        return stop_blocked(connection, current, "recovery_or_completion_unverified").await;
    };
    if state == DurableTaskState::Ready
        && let Some(turn) = settlement.turn
    {
        return continue_ready(connection, current, settlement.plan, turn, reason).await;
    }
    transition(connection, current, state, reason).await?;
    // Only `Waiting` arms a pull-request head wait; `Blocked` stays stopped.
    if state == DurableTaskState::Waiting
        && let Some((status, target)) = settlement.plan.open_at_head()
    {
        let p = settlement.plan;
        let entropy = p.tasks.runs.entropy();
        waits::arm(
            connection,
            entropy,
            &p.scope,
            &current.durable_task_id,
            target,
            status,
        )
        .await?;
    }
    let notice = (state == DurableTaskState::Blocked && reason == Some("wait_already_settled"))
        .then_some(ALREADY_SETTLED);
    let report_text = notice.unwrap_or(answer_text);
    Ok(SettledTask {
        notice,
        stop_report: report_for(current, state, reason, waiting_question, report_text),
    })
}

async fn settle_ready(
    connection: &mut PgConnection,
    current: &Current,
    settlement: DurableTaskSettlement<'_>,
    reason: &'static str,
) -> Result<SettledTask> {
    let Some(turn) = settlement.turn else {
        return stop_blocked(connection, current, "continuation_unavailable").await;
    };
    continue_ready(connection, current, settlement.plan, turn, Some(reason)).await
}

async fn stop_blocked(
    conn: &mut PgConnection,
    cur: &Current,
    reason: &'static str,
) -> Result<SettledTask> {
    transition(conn, cur, DurableTaskState::Blocked, Some(reason)).await?;
    Ok(SettledTask {
        notice: Some(UNVERIFIED),
        stop_report: Some(cur.stop_report(
            DurableTaskState::Blocked.as_str(),
            Some(reason),
            Some(UNVERIFIED),
        )),
    })
}

async fn settle_missing(
    conn: &mut PgConnection,
    cur: &Current,
    waiting_question: bool,
    answer_text: &str,
) -> Result<SettledTask> {
    if !waiting_question {
        return stop_blocked(conn, cur, "completion_unverified").await;
    }
    let next_generation = cur.generation.saturating_add(1);
    let resumed: Vec<Uuid7> = sqlx::query_scalar(include_str!("sql/advance_question_answer.sql"))
        .bind(&cur.durable_task_id)
        .bind(&cur.fleet_id)
        .bind(&cur.workspace_id)
        .bind(next_generation)
        .bind(afd_turns::Producer::QuestionAnswer.as_str())
        .bind(cur.generation)
        .bind(&cur.turn_id)
        .fetch_all(&mut *conn)
        .await
        .map_err(query("advance already-answered task approval continuation"))?;
    if !resumed.is_empty() {
        transition(
            conn,
            cur,
            DurableTaskState::Ready,
            Some("approval_answered"),
        )
        .await?;
        return Ok(SettledTask::default());
    }
    transition(conn, cur, DurableTaskState::Blocked, Some("question")).await?;
    Ok(SettledTask {
        notice: None,
        stop_report: Some(cur.stop_report(STATE_QUESTION, Some("question"), Some(answer_text))),
    })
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
        self.durable_task_id == old.durable_task_id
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
        .bind([
            afd_turns::Producer::DurableTaskContinuation.as_str(),
            afd_turns::Producer::QuestionAnswer.as_str(),
        ])
        .execute(&mut *connection)
        .await
        .map_err(query("commit task state before releasing ordinary run"))?;
    if state.is_terminal() {
        afd_cron::TimerStore::cancel_for_task(&mut *connection, &current.durable_task_id).await?;
    }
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
const ALREADY_SETTLED: &str = "Work is blocked because the pull request checks on this commit already settled without a new change.";

async fn continue_ready(
    connection: &mut PgConnection,
    current: &Current,
    plan: &PreparedReport,
    turn: afd_turns::PreparedTurn<'_>,
    reason: Option<&str>,
) -> Result<SettledTask> {
    let turn_id = plan
        .tasks
        .turns
        .stage_prepared_for_lane_without_fleet_lock(connection, turn, &current.durable_task_id)
        .await?;
    transition(connection, current, DurableTaskState::Ready, reason).await?;
    if reason == Some("validation_changed")
        && let Some((status, target)) = plan.open_at_head()
    {
        waits::record_settled(connection, &current.durable_task_id, target, status).await?;
    }
    sqlx::query(crate::durable_task::sql::BIND_TURN)
        .bind(&current.durable_task_id)
        .bind(&turn_id)
        .bind(af_core::lane::lane_type::TASK)
        .bind(af_core::lane::status::IDLE)
        .execute(&mut *connection)
        .await
        .map_err(query("bind continuation before report releases its lane"))?;
    Ok(SettledTask::default())
}
