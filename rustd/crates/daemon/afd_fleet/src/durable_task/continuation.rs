//! Native continuations are ordinary turns: their `message` is the task's
//! accepted objective, the person's own words, as a chat turn's message is,
//! beside the immutable task payload.
//!
//! A continuation carries no reply destination (`M265_001` §5): the chat run
//! started by a task stop report owes the delivery so a Slack thread hears the
//! fleet once.

use af_core::id::Uuid7;
use af_wire::turn::TurnKind;
use afd_turns::{IncomingTurn, Key, Producer, Reply};

use super::{DurableTaskRefusal, DurableTaskScope, DurableTasks, row, sql};
use crate::error::{Result, query};

/// [`sql::CONTROL_ORIGIN`]'s row: the objective and generation of a woken task.
#[derive(sqlx::FromRow)]
struct Origin {
    objective: String,
    generation: i64,
}

#[derive(Debug)]
pub(super) struct Continuation {
    scope: DurableTaskScope,
    actor: String,
    key: String,
    payload: String,
    generation: u64,
}

impl Continuation {
    /// The continuation a woken task runs at its next generation, read before
    /// the caller's transaction so its ceiling sample holds no lock.
    pub(super) async fn read_next(
        tasks: &DurableTasks,
        scope: &DurableTaskScope,
        durable_task_id: &Uuid7,
        context: &'static str,
    ) -> Result<Self> {
        let mut connection = tasks.runs.pool().acquire().await?;
        let origin: Origin = sqlx::query_as(sql::CONTROL_ORIGIN)
            .bind(durable_task_id)
            .bind(&scope.fleet_id)
            .bind(&scope.workspace_id)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(context))?
            .ok_or(DurableTaskRefusal::NotFound)?;
        let generation = row::counter(origin.generation, "generation")?
            .checked_add(1)
            .ok_or(DurableTaskRefusal::LimitExhausted)?;
        Ok(Self::new(
            scope,
            durable_task_id,
            generation,
            &origin.objective,
        ))
    }

    pub(super) fn new(
        scope: &DurableTaskScope,
        durable_task_id: &Uuid7,
        generation: u64,
        objective: &str,
    ) -> Self {
        Self {
            scope: scope.clone(),
            actor: format!("{}{}", super::CONTINUATION_ACTOR, durable_task_id.as_str()),
            key: format!("{}:{generation}", durable_task_id.as_str()),
            payload: serde_json::json!({
                "message": objective,
                "kind": "durable_task_continuation",
                "durable_task_id": durable_task_id,
                "generation": generation,
            })
            .to_string(),
            generation,
        }
    }

    /// The generation this continuation runs at.
    pub(super) const fn generation(&self) -> u64 {
        self.generation
    }

    /// Keys this continuation on the delivery that woke it, so a replayed
    /// delivery finds the turn it already admitted and wakes nothing, even
    /// after the task waits again on the same head.
    pub(super) fn woken_by(mut self, durable_task_id: &Uuid7, delivery: &str) -> Self {
        self.key = format!("{}:check:{delivery}", durable_task_id.as_str());
        self
    }

    pub(super) fn turn(&self) -> IncomingTurn<'_> {
        IncomingTurn {
            producer: Producer::DurableTaskContinuation,
            key: Key::Repeated(&self.key),
            fleet: &self.scope.fleet_id,
            workspace: &self.scope.workspace_id,
            actor: &self.actor,
            event_type: TurnKind::Continuation,
            request_json: &self.payload,
            reply: Reply::None,
            sender_id: None,
        }
    }

    pub(super) async fn confirm(&self, tasks: &DurableTasks) {
        // A lost wake ring cannot undo a committed turn; normal ledger
        // discovery still finds the row and this call's replay remains stable.
        if let Err(error) = tasks
            .turns
            .confirm(Producer::DurableTaskContinuation, &self.key)
            .await
        {
            tracing::warn!(event = "dt_wake_hint_failed", error_code = %error.code());
        }
    }
}

/// Retire superseded native work without settling an issued run or human reply.
pub(super) async fn retire(connection: &mut sqlx::PgConnection, task: &Uuid7) -> Result<()> {
    sqlx::query(include_str!("sql/retire_continuations.sql"))
        .bind(task)
        .bind([
            Producer::DurableTaskContinuation.as_str(),
            Producer::QuestionAnswer.as_str(),
            Producer::SubagentMessage.as_str(),
        ])
        .bind(af_core::turn::status::CANCELLED)
        .execute(connection)
        .await
        .map_err(query("retire never-issued obsolete task continuations"))?;
    Ok(())
}

#[cfg(test)]
#[path = "continuation_tests.rs"]
mod tests;
