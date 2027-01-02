//! Financial settlement survives a refused or stale semantic disposition.

use super::{
    DurableTaskSettlement, evidence,
    settle_commit::{continue_ready, transition},
};
use crate::{
    Result,
    durable_task::{
        DurableTaskScope, head,
        stop_report::{STATE_QUESTION, StopReport},
        waits,
    },
    error::query,
    run::Verdict,
};
use af_core::id::Uuid7;
use af_observability::metrics::label::durable_task::DurableTaskOutcome;
use af_wire::durable_task::{DurableTaskDisposition, DurableTaskEffectState, DurableTaskState};
use sqlx::PgConnection;
use std::borrow::Cow;

/// How the task's run ended, as its report says it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct RunEnd<'a> {
    /// How it ended, with its runner's words for a failure.
    pub verdict: Verdict<'a>,
    /// What it answered.
    pub answer_text: &'a str,
}

/// Outcome of settling a task run's semantic disposition.
#[derive(Debug, Default)]
pub(crate) struct SettledTask {
    pub notice: Option<Cow<'static, str>>,
    /// What the settlement counts as, when its report did not decide it.
    pub outcome: Option<DurableTaskOutcome>,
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
    end: RunEnd<'_>,
) -> Result<SettledTask> {
    let Some(current) = read_current(connection, run, runner).await? else {
        return Ok(SettledTask::default());
    };
    if is_stale(&current) {
        return Ok(SettledTask {
            notice: Some(STALE.into()),
            outcome: Some(DurableTaskOutcome::Stale),
            stop_report: None,
        });
    }
    let Some(settlement) = settlement else {
        return settle_missing(connection, &current, end).await;
    };
    if settlement.plan.restart_on_moved_head || current.head_moved {
        if let Some((expected_head, moved)) = &settlement.plan.moved_head {
            head::advance_on(connection, &current.durable_task_id, expected_head, moved).await?;
        }
        return settle_ready(connection, &current, settlement, "head_moved").await;
    }
    if !current.matches_snapshot(&settlement) {
        return stop_blocked(connection, &current, "goal_evidence_changed", None).await;
    }
    settle_with_evidence(connection, &current, settlement, end).await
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

async fn settle_with_evidence(
    connection: &mut PgConnection,
    current: &Current,
    settlement: DurableTaskSettlement<'_>,
    end: RunEnd<'_>,
) -> Result<SettledTask> {
    if current.input_sequence > current.covered_input_sequence {
        return settle_ready(connection, current, settlement, "unread_input").await;
    }
    let decided = evidence::decide(connection, current, &settlement).await?;
    let Some((state, reason)) = decided else {
        let unverified = "recovery_or_completion_unverified";
        return stop_blocked(connection, current, unverified, None).await;
    };
    super::settle_commit::record_assessment(connection, current, settlement.plan, state, reason)
        .await?;
    if state == DurableTaskState::Ready {
        let (plan, turn) = (settlement.plan, settlement.turn);
        return continue_ready(connection, current, plan, turn, reason).await;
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
    let notice = outcome_notice(settlement.plan, reason);
    let report_text = notice.unwrap_or(end.answer_text);
    Ok(SettledTask {
        notice: notice.map(Cow::Borrowed),
        outcome: notice
            .filter(|_| state == DurableTaskState::Blocked)
            .map(|_| DurableTaskOutcome::Unavailable),
        stop_report: report_for(current, state, reason, end.verdict.waiting(), report_text),
    })
}

fn outcome_notice(plan: &super::PreparedReport, reason: Option<&str>) -> Option<&'static str> {
    match reason {
        Some("wait_already_settled") => Some(ALREADY_SETTLED),
        Some("validation_failed") => Some(VALIDATION_FAILED),
        Some("validation_missing") => Some(VALIDATION_MISSING),
        Some("validation_pending")
            if plan
                .input
                .as_ref()
                .is_some_and(|input| input.disposition == DurableTaskDisposition::Complete) =>
        {
            Some(VALIDATION_PENDING)
        }
        _ => None,
    }
}

async fn settle_ready(
    connection: &mut PgConnection,
    current: &Current,
    settlement: DurableTaskSettlement<'_>,
    reason: &'static str,
) -> Result<SettledTask> {
    let (plan, turn) = (settlement.plan, settlement.turn);
    continue_ready(connection, current, plan, turn, Some(reason)).await
}

/// Blocks the task under `reason`. `failure` is why its run failed, which is
/// what the person and the fleet read; without one the evidence is the cause.
async fn stop_blocked(
    conn: &mut PgConnection,
    cur: &Current,
    reason: &'static str,
    failure: Option<&str>,
) -> Result<SettledTask> {
    let (notice, outcome) = (blocked_notice(failure), DurableTaskOutcome::Unverified);
    block(conn, cur, reason, notice, outcome).await
}

/// Blocks the task under `reason`, telling the person and the fleet `notice`.
async fn block(
    conn: &mut PgConnection,
    cur: &Current,
    reason: &'static str,
    notice: Cow<'static, str>,
    outcome: DurableTaskOutcome,
) -> Result<SettledTask> {
    transition(conn, cur, DurableTaskState::Blocked, Some(reason)).await?;
    Ok(SettledTask {
        stop_report: Some(cur.stop_report(
            DurableTaskState::Blocked.as_str(),
            Some(reason),
            Some(&notice),
        )),
        notice: Some(notice),
        outcome: Some(outcome),
    })
}

/// What a blocked task says: the failure that ended its run, when there was one.
fn blocked_notice(failure: Option<&str>) -> Cow<'static, str> {
    failure
        .map(|detail| detail.trim().trim_end_matches('.'))
        .filter(|detail| !detail.is_empty())
        .map_or(Cow::Borrowed(UNVERIFIED), |detail| {
            Cow::Owned(format!(
                "Work is blocked because its run ended without a result: {detail}. \
                 Resume the task to try again from its last saved progress."
            ))
        })
}

async fn settle_missing(
    conn: &mut PgConnection,
    cur: &Current,
    end: RunEnd<'_>,
) -> Result<SettledTask> {
    if end.verdict.stopped() {
        let (notice, outcome) = (RUN_STOPPED.into(), DurableTaskOutcome::Accepted);
        return block(conn, cur, "run_stopped", notice, outcome).await;
    }
    if !end.verdict.waiting() {
        return stop_blocked(conn, cur, "completion_unverified", end.verdict.detail()).await;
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
        outcome: None,
        stop_report: Some(cur.stop_report(STATE_QUESTION, Some("question"), Some(end.answer_text))),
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

const STALE: &str =
    "This task changed while the run was finishing. Its current state is preserved.";
const UNVERIFIED: &str =
    "Work is blocked because its completion or recovery evidence could not be verified.";
const RUN_STOPPED: &str = "Work is blocked because someone stopped its run. Resume the task to go on from its last saved progress.";
const ALREADY_SETTLED: &str = "Work is blocked because the pull request checks on this commit already settled without a new change.";
const VALIDATION_FAILED: &str = "Work is blocked because checks on the current pull request commit did not pass. Inspect those checks before resuming.";
const VALIDATION_MISSING: &str = "Work is blocked because no checks were found on the current pull request commit. Verify the checks before resuming.";
const VALIDATION_PENDING: &str =
    "The task is waiting for checks on the current pull request commit.";
