//! Zero-dependency Postgres fallback implementation of [`MemoryBackend`].

use std::time::Duration;

use af_core::id::Uuid7;
use async_trait::async_trait;

use super::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};
use crate::postgres::PgStore;
use crate::record::Owner;

/// Fallback backend reading directly from Postgres `memory.entries`.
#[derive(Debug, Clone)]
pub struct PgTextBackend {
    store: PgStore,
}

impl PgTextBackend {
    /// Wraps an existing [`PgStore`].
    #[must_use]
    pub const fn new(store: PgStore) -> Self {
        Self { store }
    }
}

#[async_trait]
impl MemoryBackend for PgTextBackend {
    fn name(&self) -> &'static str {
        "pg_text"
    }

    async fn search(
        &self,
        scope: &MemoryScope,
        query: &str,
        limit: usize,
        _timeout: Duration,
    ) -> Result<Vec<MemoryHit>, BackendError> {
        let owner = Owner {
            workspace: &scope.workspace_id,
            fleet: &scope.fleet_id,
        };
        let records = self
            .store
            .search(owner, scope.include_shared, query, limit)
            .await
            .map_err(|err| BackendError::Unavailable(err.to_string()))?;
        Ok(records
            .into_iter()
            .map(|rec| MemoryHit {
                id: rec.key,
                content: rec.content,
                score: 1.0,
                writer_fleet_id: Some(rec.fleet.as_str().to_owned()),
                shared: rec.visibility.is_workspace(),
            })
            .collect())
    }

    async fn ingest_turn(
        &self,
        _scope: &MemoryScope,
        _turn: &ScrubbedTurn,
        _timeout: Duration,
    ) -> Result<(), BackendError> {
        // Explicit `memory_store` calls already persist into `memory.entries`.
        Ok(())
    }

    async fn purge_fleet(
        &self,
        _workspace_id: &Uuid7,
        _fleet_id: &Uuid7,
    ) -> Result<(), BackendError> {
        // `memory.entries` cascades through `ON DELETE CASCADE` on `fleet.fleets`.
        Ok(())
    }

    async fn purge_workspace(&self, _workspace_id: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }
}
