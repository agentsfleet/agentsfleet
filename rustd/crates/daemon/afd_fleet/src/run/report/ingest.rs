//! Best-effort async memory ingestion enqueue after a turn settles (`M269_001` §3).
//!
//! Runs after `Committed::Settled` commits so a slow or degraded memory queue
//! never delays or fails turn settlement. Every turn passes through
//! `af_secrets::Scrub` over all workspace static secrets before entering
//! `memory.ingest_jobs`.

use af_core::error_code::{Coded as _, Logged};
use af_wire::turn::message_of;
use afd_memory::ScrubbedTurn;
use jiff::Timestamp;

use crate::run::{pull::RunService, settle::Reported};

const SELECT_TURN_REQUEST: &str = include_str!("../sql/select_turn_request.sql");

impl RunService {
    /// Enqueues a settled turn into `memory.ingest_jobs` when an external
    /// semantic memory backend is attached. Never fails the report.
    pub(super) async fn enqueue_memory_ingest(&self, run: &Reported, answer: &str, now: Timestamp) {
        let Some(backend) = self.memories.backend() else {
            return;
        };
        if answer.trim().is_empty() || !backend.can_ingest().await {
            return;
        }
        let user_message = self
            .load_turn_prompt(&run.workspace_id, &run.fleet_id, &run.turn_id)
            .await;
        let scrub = match self.workspace_scrubber(&run.workspace_id).await {
            Ok(scrub) => scrub,
            Err(err) => {
                let Logged { error_code, reason } = err.logged();
                let (fleet_id, turn_id) = (run.fleet_id.as_str(), run.turn_id.as_str());
                tracing::warn!(
                    fleet_id,
                    error_code,
                    turn_id,
                    reason,
                    event = "memory_ingest_scrub_failed"
                );
                return;
            }
        };
        let shared = self.fleet_publishes_memory(&run.fleet_id).await;
        let scrubbed = ScrubbedTurn::scrub(
            run.turn_id.clone(),
            &scrub,
            user_message,
            answer.to_owned(),
            shared,
        );
        if let Err(err) = self
            .memories
            .enqueue_turn(&run.workspace_id, &run.fleet_id, &scrubbed, now)
            .await
        {
            let Logged { error_code, reason } = err.logged();
            let (fleet_id, turn_id) = (run.fleet_id.as_str(), run.turn_id.as_str());
            tracing::warn!(
                fleet_id,
                error_code,
                turn_id,
                reason,
                event = "memory_ingest_enqueue_failed"
            );
        }
    }

    async fn load_turn_prompt(
        &self,
        workspace_id: &af_core::id::Uuid7,
        fleet_id: &af_core::id::Uuid7,
        turn_id: &af_core::id::Uuid7,
    ) -> String {
        let Ok(mut conn) = self.runs.pool().acquire().await else {
            return String::new();
        };
        let raw: Option<String> = sqlx::query_scalar(SELECT_TURN_REQUEST)
            .bind(turn_id)
            .bind(fleet_id)
            .bind(workspace_id)
            .fetch_optional(&mut *conn)
            .await
            .ok()
            .flatten();
        raw.as_deref()
            .map(message_of)
            .map_or_default(std::borrow::Cow::into_owned)
    }

    async fn fleet_publishes_memory(&self, fleet_id: &af_core::id::Uuid7) -> bool {
        self.memories.publish_grant(fleet_id).await
    }
}

#[cfg(test)]
#[path = "ingest_tests.rs"]
mod tests;
