//! A steer hands fleet-written text to an unfinished task without granting
//! the calling run the task's execution: a waiting or blocked task's wait is
//! cancelled and its continuation queued, all in one SQL statement (`S9(a)`).

use super::super::{
    DurableTaskBinding, DurableTaskRefusal, DurableTaskScope, DurableTasks, PreparedPlan,
    continuation::Continuation, fetch, guard, row,
};
use super::{NO_INTERPRETATION, prepare::Wake};
use crate::{Result, error::query};
use af_core::id::Uuid7;
use af_wire::durable_task::{DurableTaskInputAction, DurableTaskState};
use sqlx::PgConnection;

#[derive(sqlx::FromRow)]
struct Origin {
    objective: String,
    generation: i64,
    state: String,
    queued: bool,
}
#[derive(sqlx::FromRow)]
struct Locked {
    generation: i64,
    state: String,
}

pub(super) async fn wake(
    tasks: &DurableTasks,
    scope: &DurableTaskScope,
    id: &Uuid7,
) -> Result<Option<Wake>> {
    let origin: Origin = fetch::rows(
        tasks.runs.pool(),
        sqlx::query_as(include_str!("sql/input_origin.sql"))
            .bind(id)
            .bind(&scope.fleet_id)
            .bind(&scope.workspace_id)
            .bind(afd_turns::Producer::SubagentMessage.as_str()),
        "prepare human-input continuation",
    )
    .await?
    .into_iter()
    .next()
    .ok_or(DurableTaskRefusal::NotFound)?;
    if origin.queued
        || !matches!(
            row::state(&origin.state)?,
            DurableTaskState::Waiting | DurableTaskState::Blocked
        )
    {
        return Ok(None);
    }
    let generation = row::counter(origin.generation, "generation")?;
    Ok(Some(Wake {
        generation,
        continuation: Continuation::new(
            scope,
            id,
            generation
                .checked_add(1)
                .ok_or(DurableTaskRefusal::LimitExhausted)?,
            &origin.objective,
        ),
    }))
}

pub(super) struct AcceptedSteer {
    pub queued: bool,
    pub resource_version: u64,
}

#[expect(
    clippy::too_many_arguments,
    reason = "internal steer acceptance helper keeping transaction inputs explicit"
)]
pub(super) async fn accept(
    connection: &mut PgConnection,
    current: &guard::RunRow,
    plan: &PreparedPlan,
    ordinal: usize,
    id: &Uuid7,
    text: &str,
    binding: &mut DurableTaskBinding,
    wake: Option<&Wake>,
) -> Result<AcceptedSteer> {
    let state = lock_and_check_steer_state(connection, id, current, wake).await?;
    let queued = wake.is_some();
    let ordinal = row::sql_small_counter(ordinal, "ordinal")?;
    let (sequence, generation, resource_version): (i64, i64, i64) =
        sqlx::query_as(include_str!("sql/accept_steer.sql"))
            .bind(id)
            .bind(&current.fleet_id)
            .bind(&current.workspace_id)
            .bind(&binding.item_id)
            .bind(&plan.source_turn_id)
            .bind(&plan.binding_key)
            .bind(ordinal)
            .bind(&plan.digest)
            .bind(DurableTaskInputAction::Steer.as_str())
            .bind(queued)
            .bind(DurableTaskState::Ready.as_str())
            .bind([
                afd_turns::Producer::DurableTaskContinuation.as_str(),
                afd_turns::Producer::QuestionAnswer.as_str(),
                afd_turns::Producer::SubagentMessage.as_str(),
            ])
            .bind(text)
            .bind(NO_INTERPRETATION)
            .bind(af_core::turn::status::CANCELLED)
            .fetch_one(&mut *connection)
            .await
            .map_err(query("accept steered input and write binding receipt"))?;
    binding.applies_here =
        current.durable_task_id.as_ref() == Some(id) && state == DurableTaskState::Running;
    binding.input_sequence = Some(row::counter(sequence, "input sequence")?);
    binding.durable_task_generation = Some(row::counter(generation, "generation")?);
    let resource_version = row::counter(resource_version, "resource version")?;
    Ok(AcceptedSteer {
        queued,
        resource_version,
    })
}

async fn lock_and_check_steer_state(
    connection: &mut PgConnection,
    id: &Uuid7,
    current: &guard::RunRow,
    wake: Option<&Wake>,
) -> Result<DurableTaskState> {
    let locked: Locked = sqlx::query_as(super::super::sql::LOCK_DURABLE_TASK)
        .bind(id)
        .bind(&current.fleet_id)
        .bind(&current.workspace_id)
        .fetch_optional(&mut *connection)
        .await
        .map_err(query("lock accepted input target"))?
        .ok_or(DurableTaskRefusal::NotFound)?;
    let state = row::state(&locked.state)?;
    // A finished task takes no more input: it is no longer one a run may name.
    if state.is_terminal() {
        return Err(DurableTaskRefusal::NotFound.into());
    }
    if let Some(wake) = wake {
        if row::counter(locked.generation, "generation")? != wake.generation
            || !matches!(state, DurableTaskState::Waiting | DurableTaskState::Blocked)
        {
            return Err(DurableTaskRefusal::StaleState.into());
        }
    } else if matches!(state, DurableTaskState::Waiting | DurableTaskState::Blocked)
        && !has_queued_continuation(connection, id, locked.generation).await?
    {
        return Err(DurableTaskRefusal::StaleState.into());
    }
    Ok(state)
}

async fn has_queued_continuation(
    connection: &mut PgConnection,
    durable_task_id: &Uuid7,
    generation: i64,
) -> Result<bool> {
    sqlx::query_scalar(include_str!("sql/queued_continuation.sql"))
        .bind(durable_task_id)
        .bind(generation)
        .bind(afd_turns::Producer::SubagentMessage.as_str())
        .fetch_one(connection)
        .await
        .map_err(query("check queued continuation before unwaking steer"))
}
