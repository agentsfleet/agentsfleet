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
            .workspace_scrubber(&id(4), &id(1))
            .await
            .err()
            .map(|e| e.code()),
        Some(af_core::error_code::INTERNAL_DB_UNAVAILABLE)
    );
    assert_eq!(service.load_turn_prompt(&id(3), &id(2), &id(5)).await, "");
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
