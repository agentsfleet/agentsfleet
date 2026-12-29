//! Write one binding call through the already locked source and fleet thread.
//!
//! A binding a tool made never attaches its task to the calling run: a new
//! task is written `ready` with its continuation turn staged, and the
//! continuation is assigned as the task's first run, prepared before its
//! sandbox. The calling run stays an ordinary run.

use std::collections::HashMap;

use super::super::{
    DurableTaskBinding, DurableTasks, PreparedItem, PreparedPlan, guard::RunRow, row, sql,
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
    pub announced: Vec<(Uuid7, u64)>,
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
        let mut versions: HashMap<Uuid7, u64> = HashMap::with_capacity(identities.len());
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
                    self.apply_new(connection, task, item, binding, ordinal, &mut versions)
                        .await?
                }
                PreparedItem::Steer {
                    durable_task_id,
                    text,
                } => {
                    let accepted = input::accept(
                        connection,
                        self.current,
                        self.plan,
                        ordinal,
                        durable_task_id,
                        text,
                        binding,
                        continuations.get(ordinal).and_then(Option::as_ref),
                    )
                    .await?;
                    versions.insert(durable_task_id.clone(), accepted.resource_version);
                    accepted.queued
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
        let announced = identities
            .iter()
            .filter_map(|binding| {
                let task = binding.durable_task_id.as_ref()?;
                let version = versions.get(task).copied()?;
                Some((task.clone(), version))
            })
            .collect();
        Ok(Written {
            bound: self.current.durable_task_id.clone(),
            queued,
            announced,
        })
    }

    async fn apply_new(
        &self,
        connection: &mut sqlx::PgConnection,
        task: &super::super::PreparedDurableTask,
        item: &PreparedItem,
        binding: &mut DurableTaskBinding,
        ordinal: usize,
        versions: &mut HashMap<Uuid7, u64>,
    ) -> Result<bool> {
        if let Some((existing_id, existing_gen, existing_version)) =
            self.active_target_match(connection, task).await?
        {
            binding.durable_task_id = Some(existing_id.clone());
            binding.durable_task_generation = Some(u64::try_from(existing_gen).unwrap_or(1));
            binding.applies_here = false;
            insert::item(connection, self.current, self.plan, item, binding, ordinal).await?;
            versions.insert(
                existing_id.clone(),
                row::counter(existing_version, "resource version")?,
            );
            let (event, workspace_id, fleet_id, durable_task_id) = (
                &"durable_task_deduped_existing_target",
                self.current.workspace_id.as_str(),
                self.current.fleet_id.as_str(),
                existing_id.as_str(),
            );
            tracing::info!(event, workspace_id, fleet_id, durable_task_id);
            return Ok(false);
        }
        insert::item(connection, self.current, self.plan, item, binding, ordinal).await?;
        let (task_id, version) = self.new_durable_task(connection, task, binding).await?;
        versions.insert(task_id, version);
        self.log_event_start();
        Ok(true)
    }

    /// Writes a new task `ready`, its first run left to the staged
    /// continuation.
    async fn new_durable_task(
        &self,
        connection: &mut sqlx::PgConnection,
        task: &super::super::PreparedDurableTask,
        binding: &mut DurableTaskBinding,
    ) -> Result<(Uuid7, u64)> {
        let inserted = insert::task(connection, self.current, task, binding, self.source).await?;
        binding.applies_here = false;
        binding.durable_task_generation = Some(1);
        Ok(inserted)
    }

    async fn active_target_match(
        &self,
        connection: &mut sqlx::PgConnection,
        task: &super::super::PreparedDurableTask,
    ) -> Result<Option<(Uuid7, i64, i64)>> {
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
        sqlx::query_as::<_, (Uuid7, i64, i64)>(sql::FIND_ACTIVE_BY_TARGET)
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
            let (event, workspace_id, fleet_id) = (
                &"durable_task_started_by_event",
                self.current.workspace_id.as_str(),
                self.current.fleet_id.as_str(),
            );
            tracing::info!(event, workspace_id, fleet_id, producer);
        }
    }
}
