//! Database transition and continuation-binding commits for durable task report settlement.

use af_wire::durable_task::DurableTaskState;
use sqlx::PgConnection;

use super::{
    PreparedReport,
    settle::{Current, SettledTask},
};
use crate::{Result, durable_task::waits, error::query};

pub(super) async fn transition(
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
        .bind(afd_turns::Producer::SubagentMessage.as_str())
        .bind(state == DurableTaskState::Ready)
        .bind(af_core::turn::status::CANCELLED)
        .execute(&mut *connection)
        .await
        .map_err(query("commit task state before releasing ordinary run"))?;
    if state.is_terminal() {
        afd_cron::TimerStore::cancel_for_task(&mut *connection, &current.durable_task_id).await?;
    }
    let (event, durable_task_id, state_str) = (
        "dt_transition",
        current.durable_task_id.as_str(),
        state.as_str(),
    );
    tracing::info!(event, durable_task_id, state = state_str, reason);
    Ok(())
}

pub(super) async fn continue_ready(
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

/// Record only accepted, paid decisions, on the same connection as the state
/// transition. A stale or unverified report is never an assessment.
pub(super) async fn record_assessment(
    connection: &mut PgConnection,
    current: &Current,
    plan: &PreparedReport,
    state: DurableTaskState,
    reason: Option<&str>,
) -> Result<()> {
    let Some(call) = plan
        .input
        .as_ref()
        .and_then(|input| input.decision_call_id.as_deref())
    else {
        return Ok(());
    };
    sqlx::query_scalar::<_, af_core::id::Uuid7>(include_str!("sql/record_assessment.sql"))
        .bind(&current.durable_task_id)
        .bind(crate::durable_task::guard::wire(call)?)
        .bind(&plan.run_id)
        .bind(state.as_str())
        .bind(reason)
        .fetch_one(connection)
        .await
        .map_err(query("record the assessed task version before settlement"))?;
    Ok(())
}
