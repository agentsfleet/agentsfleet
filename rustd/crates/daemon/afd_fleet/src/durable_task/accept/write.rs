//! Write one binding call through the already locked source and fleet thread.
//!
//! A binding a tool made never attaches its task to the calling run: a new
//! task is written `ready` with its continuation turn staged, and the
//! continuation is assigned as the task's first run, prepared before its
//! sandbox. The calling run stays an ordinary run.

use super::super::{
    DurableTaskBinding, DurableTasks, PreparedItem, PreparedPlan, guard::RunRow, sql,
};
use super::{input, insert, prepare::Wake, source::Source};
use crate::Result;
use crate::error::query;
use af_core::id::Uuid7;
use af_wire::durable_task::DurableTaskState;
use afd_turns::PreparedTurn;

pub(super) struct Writer<'a> {
    pub tasks: &'a DurableTasks,
    pub current: &'a RunRow,
    pub source: &'a Source,
    pub plan: &'a PreparedPlan,
}

pub(super) struct Written {
    pub bound: Option<Uuid7>,
    pub queued: Vec<usize>,
}

impl Writer<'_> {
    pub(super) async fn apply(
        &self,
        connection: &mut sqlx::PgConnection,
        identities: &mut [DurableTaskBinding],
        continuations: &[Option<Wake>],
        prepared: Vec<Option<PreparedTurn<'_>>>,
    ) -> Result<Written> {
        let mut queued = Vec::new();
        for (ordinal, ((item, binding), continuation)) in self
            .plan
            .items
            .iter()
            .zip(identities.iter_mut())
            .zip(prepared)
            .enumerate()
        {
            let should_queue = match item {
                PreparedItem::New { task } => {
                    if let Some((existing_id, existing_gen)) =
                        self.active_target_match(connection, task).await?
                    {
                        binding.durable_task_id = Some(existing_id.clone());
                        binding.durable_task_generation =
                            Some(u64::try_from(existing_gen).unwrap_or(1));
                        binding.applies_here = false;
                        insert::item(connection, self.current, self.plan, item, binding, ordinal)
                            .await?;
                        let (workspace_id, fleet_id, durable_task_id) = (
                            self.current.workspace_id.as_str(),
                            self.current.fleet_id.as_str(),
                            existing_id.as_str(),
                        );
                        tracing::info!(
                            event = "durable_task_deduped_existing_target",
                            workspace_id,
                            fleet_id,
                            durable_task_id
                        );
                        false
                    } else {
                        insert::item(connection, self.current, self.plan, item, binding, ordinal)
                            .await?;
                        self.new_durable_task(connection, task, binding).await?;
                        self.log_event_start();
                        true
                    }
                }
                PreparedItem::Steer { text, .. } => {
                    input::accept(
                        connection,
                        self.current,
                        self.plan,
                        ordinal,
                        text,
                        binding,
                        continuations.get(ordinal).and_then(Option::as_ref),
                    )
                    .await?
                }
            };
            if should_queue {
                let task_lane_id = binding
                    .durable_task_id
                    .as_ref()
                    .ok_or(super::super::DurableTaskRefusal::InvalidTarget)?;
                let admitted = self
                    .tasks
                    .turns
                    .stage_for_lane(
                        connection,
                        continuation.ok_or(super::super::DurableTaskRefusal::StaleState)?,
                        task_lane_id,
                    )
                    .await?;
                insert::bind_turn(connection, &admitted.stored.id, binding).await?;
                queued.push(ordinal);
            }
        }
        Ok(Written {
            bound: self.current.durable_task_id.clone(),
            queued,
        })
    }

    /// Writes a new task `ready`, its first run left to the staged
    /// continuation.
    async fn new_durable_task(
        &self,
        connection: &mut sqlx::PgConnection,
        task: &super::super::PreparedDurableTask,
        binding: &mut DurableTaskBinding,
    ) -> Result<()> {
        insert::task(connection, self.current, task, binding, self.source).await?;
        binding.applies_here = false;
        binding.durable_task_generation = Some(1);
        Ok(())
    }

    async fn active_target_match(
        &self,
        connection: &mut sqlx::PgConnection,
        task: &super::super::PreparedDurableTask,
    ) -> Result<Option<(Uuid7, i64)>> {
        if !super::source::is_event_source(&self.source.producer) {
            return Ok(None);
        }
        let Ok(super::super::github::StoredTarget::ExistingPr(_)) =
            serde_json::from_str::<super::super::github::StoredTarget>(&task.target_json)
        else {
            return Ok(None);
        };
        let terminal = [
            DurableTaskState::Done.as_str(),
            DurableTaskState::Cancelled.as_str(),
        ];
        sqlx::query_as::<_, (Uuid7, i64)>(sql::FIND_ACTIVE_BY_TARGET)
            .bind(&self.current.fleet_id)
            .bind(&self.current.workspace_id)
            .bind(&task.target_json)
            .bind(&terminal[..])
            .fetch_optional(connection)
            .await
            .map_err(query("find active durable task by target"))
    }

    fn log_event_start(&self) {
        let producer = self.source.producer.as_str();
        if super::source::is_event_source(producer) {
            let (workspace_id, fleet_id) = (
                self.current.workspace_id.as_str(),
                self.current.fleet_id.as_str(),
            );
            tracing::info!(
                event = "durable_task_started_by_event",
                workspace_id,
                fleet_id,
                producer
            );
        }
    }
}
