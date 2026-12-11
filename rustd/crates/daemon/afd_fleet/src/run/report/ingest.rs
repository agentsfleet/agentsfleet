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
        let Some(backend) = self.memories.backend() else {
            return;
        };
        if answer.trim().is_empty() || !backend.can_ingest().await {
            return;
        }
        let user_message = self.load_turn_prompt(&run.turn_id).await;
        let Ok(scrub) = self.workspace_scrubber(&run.workspace_id).await else {
            let (fleet_id, turn_id) = (run.fleet_id.as_str(), run.turn_id.as_str());
            tracing::warn!(fleet_id, turn_id, event = "memory_ingest_scrub_failed");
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
            let (fleet_id, turn_id, reason) =
                (run.fleet_id.as_str(), run.turn_id.as_str(), err.to_string());
            tracing::warn!(
                fleet_id,
                turn_id,
                reason,
                event = "memory_ingest_enqueue_failed"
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
        let entries = self.vault.directory().list(workspace_id).await?;
        let names: Vec<_> = entries
            .iter()
            .map(|entry| entry.name.as_str())
            .filter(|name| *name != afd_vault::CHECKPOINT_KEY_NAME)
            .collect();
        let declared = afd_credential::secrets::declared(
            &self.vault,
            workspace_id,
            &names,
            self.broker.connectors(),
        )
        .await?;
        Ok(Scrub::of(
            StaticSecrets::of_map(declared.secrets_map()).values(),
        )?)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use af_core::id::Uuid7;
    use afd_memory::backend::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};

    use crate::run::affinity::Fence;
    use crate::run::settle::Reported;
    use crate::run::test_dead::{AT, id, plane};

    #[derive(Debug)]
    struct ReadyBackend;

    #[async_trait::async_trait]
    impl MemoryBackend for ReadyBackend {
        fn name(&self) -> &'static str {
            "ready_test"
        }
        async fn search(
            &self,
            _: &MemoryScope,
            _: &str,
            _: usize,
            _: Duration,
        ) -> Result<Vec<MemoryHit>, BackendError> {
            Ok(Vec::new())
        }
        async fn ingest_turn(
            &self,
            _: &MemoryScope,
            _: &ScrubbedTurn,
            _: Duration,
        ) -> Result<(), BackendError> {
            Ok(())
        }
        async fn purge_fleet(&self, _: &Uuid7, _: &Uuid7) -> Result<(), BackendError> {
            Ok(())
        }
        async fn purge_workspace(&self, _: &Uuid7) -> Result<(), BackendError> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn a_vault_outage_prevents_memory_ingestion_without_masking() {
        let mut service = plane();
        service.memories = service
            .memories
            .with_backend(Arc::new(ReadyBackend), Duration::from_secs(1));
        assert_eq!(
            service
                .workspace_scrubber(&id(1))
                .await
                .err()
                .map(|e| e.code()),
            Some(af_core::error_code::INTERNAL_DB_UNAVAILABLE)
        );
        assert_eq!(service.load_turn_prompt(&id(1)).await, "");
        let reported = Reported {
            lane_id: id(1),
            lane_type: "chat".into(),
            parent_lane_id: None,
            fleet_id: id(2),
            workspace_id: id(3),
            tenant_id: id(4),
            turn_id: id(5),
            actor: "user".into(),
            posture: "platform".into(),
            provider: "openai".into(),
            model: "gpt".into(),
            fence: Fence::from_i64(1),
            run_created_at: AT,
            turn_created_at: AT,
            durable_task: false,
            catalogue_version: None,
        };
        service.enqueue_memory_ingest(&reported, "answer", AT).await;
    }
}
