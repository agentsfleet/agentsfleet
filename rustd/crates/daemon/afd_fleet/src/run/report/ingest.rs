//! Best-effort async memory ingestion enqueue after a turn settles (`M269_001` §3).
//!
//! Runs after `Committed::Settled` commits so a slow or degraded memory queue
//! never delays or fails turn settlement. Every turn passes through
//! `af_secrets::Scrub` over all workspace static secrets before entering
//! `memory.ingest_jobs`.

use af_secrets::{Scrub, StaticSecrets};
use af_wire::turn::message_of;
use afd_memory::ScrubbedTurn;
use jiff::Timestamp;

use crate::run::{pull::RunService, settle::Reported};

const SELECT_TURN_REQUEST: &str = include_str!("../sql/select_turn_request.sql");

impl RunService {
    /// Enqueues a settled turn into `memory.ingest_jobs` when an external
    /// semantic memory backend is attached. Never fails the report.
    pub(super) async fn enqueue_memory_ingest(&self, run: &Reported, answer: &str, now: Timestamp) {
        if self.memories.backend().is_none() || answer.trim().is_empty() {
            return;
        }
        let user_message = self.load_turn_prompt(&run.turn_id).await;
        let Ok(scrub) = self.workspace_scrubber(&run.workspace_id).await else {
            tracing::warn!(
                fleet_id = run.fleet_id.as_str(),
                turn_id = run.turn_id.as_str(),
                event = "memory_ingest_scrub_failed",
                "skipped memory ingest because workspace secret scrubber could not be built"
            );
            return;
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
            let reason = err.to_string();
            tracing::warn!(
                fleet_id = run.fleet_id.as_str(),
                turn_id = run.turn_id.as_str(),
                reason,
                event = "memory_ingest_enqueue_failed",
                "failed to enqueue settled turn for async memory ingestion"
            );
        }
    }

    async fn load_turn_prompt(&self, turn_id: &af_core::id::Uuid7) -> String {
        let Ok(mut conn) = self.runs.pool().acquire().await else {
            return String::new();
        };
        let raw: Option<String> = sqlx::query_scalar(SELECT_TURN_REQUEST)
            .bind(turn_id)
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

    async fn workspace_scrubber(&self, workspace_id: &af_core::id::Uuid7) -> crate::Result<Scrub> {
        let names = self
            .vault
            .directory()
            .list(workspace_id)
            .await
            .map_or_default(|entries| {
                entries
                    .into_iter()
                    .map(|entry| entry.name)
                    .collect::<Vec<_>>()
            });
        if names.is_empty() {
            return Ok(Scrub::of(std::iter::empty::<(String, &str)>())?);
        }
        let name_refs: Vec<&str> = names.iter().map(String::as_str).collect();
        let declared = afd_credential::secrets::declared(
            &self.vault,
            workspace_id,
            &name_refs,
            self.broker.connectors(),
        )
        .await?;
        Ok(Scrub::of(
            StaticSecrets::of_map(declared.secrets_map()).values(),
        )?)
    }
}
