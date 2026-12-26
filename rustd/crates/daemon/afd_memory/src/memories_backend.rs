//! Semantic backend, async turn-settle ingest enqueue, and purge methods on [`Memories`].

use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_observability::metrics::label::memory::MemoryOperation;
use jiff::Timestamp;
use tokio::sync::Notify;

use crate::backend::{MemoryBackend, ScrubbedTurn, log_degraded};
use crate::error::Result;
use crate::memories::Memories;

impl Memories {
    /// Attaches a semantic [`MemoryBackend`] with an explicit recall deadline.
    #[must_use]
    pub fn with_backend(self, backend: Arc<dyn MemoryBackend>, recall_timeout: Duration) -> Self {
        self.replace_backend(backend, recall_timeout)
    }

    /// Notification channel pulsed whenever a new settled turn is enqueued for
    /// async backend ingestion.
    #[must_use]
    pub fn ingest_wake(&self) -> Arc<Notify> {
        self.wake_handle()
    }

    /// The configured external semantic backend, if enabled.
    #[must_use]
    pub fn backend(&self) -> Option<Arc<dyn MemoryBackend>> {
        self.backend_handle()
    }

    /// Enqueues a secret-scrubbed settled turn for async backend extraction.
    ///
    /// # Errors
    /// Reports a datastore failure.
    pub async fn enqueue_turn(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turn: &ScrubbedTurn,
        now: Timestamp,
    ) -> Result<bool> {
        let inserted = crate::ingest::enqueue(
            &self.store().database,
            self.entropy(),
            workspace,
            fleet,
            turn,
            now,
        )
        .await?;
        if inserted {
            self.wake_handle().notify_one();
            if let Some(bus) = self.bus_handle() {
                let subject = afd_bus::Subject::MemoryIngestWake;
                let outcome = bus.publish(&subject, "").await;
                afd_bus::observe_notification(&subject, outcome);
            }
        }
        Ok(inserted)
    }

    /// Whether `fleet` holds the workspace-publish grant (reads Postgres only).
    pub async fn publish_grant(&self, fleet: &Uuid7) -> bool {
        self.access(fleet)
            .await
            .is_ok_and(|access| access.grants.publish)
    }

    /// Best-effort purge of one fleet's rows in the external memory backend.
    pub async fn purge_fleet(&self, workspace: &Uuid7, fleet: &Uuid7) {
        let Some(backend) = self.backend() else {
            return;
        };
        if let Err(err) = backend.purge_fleet(workspace, fleet).await {
            log_degraded(MemoryOperation::PurgeFleet, &err);
        }
    }

    /// Best-effort purge of an entire workspace's rows in the external memory backend.
    pub async fn purge_workspace(&self, workspace: &Uuid7) {
        let Some(backend) = self.backend() else {
            return;
        };
        if let Err(err) = backend.purge_workspace(workspace).await {
            log_degraded(MemoryOperation::PurgeWorkspace, &err);
        }
    }
}
