//! Native Rust hybrid semantic + full-text memory engine over Postgres 19
//! `memory.entries` (`pgvector` HNSW cosine + `GIN` `tsvector` Reciprocal Rank
//! Fusion + single-call fact extraction/reconciliation).

mod cooldown;
mod keys;
mod mutations;
mod openai;
#[cfg(test)]
mod openai_tests;
#[cfg(test)]
mod quota_tests;
mod reconcile;
mod store;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::SecretString;
use af_observability::metrics::label::memory::MemoryOperation;
use afd_db::Db;
use async_trait::async_trait;
use tokio::time::Instant;
use tracing::Instrument as _;

pub use self::keys::{HybridKeySource, KeyLookup, StaticKeySource};

use self::cooldown::KeyCooldown;
use self::openai::ExistingFact;
use self::reconcile::{collect_texts, merge_candidates, prepare_mutations, turn_query_text};
use super::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn, log_degraded};

/// Default OpenAI-compatible base URL for embeddings and fact reconciliation.
pub const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
/// Default lightweight extraction/reconciliation model.
pub const DEFAULT_LLM_MODEL: &str = "gpt-5.4-nano";
/// Default 1536-dimension embedding model matching `memory.entries.embedding`.
pub const DEFAULT_EMBED_MODEL: &str = "text-embedding-3-small";

const EXISTING_FACT_WINDOW: usize = 30;
const RELATED_FACT_WINDOW: usize = 15;
const RECENT_FACT_WINDOW: usize = 15;

/// Non-secret configuration for [`PgHybridBackend`].
#[derive(Debug, Clone)]
pub struct HybridConfig {
    /// OpenAI-compatible API base URL (e.g. `https://api.openai.com/v1`).
    pub openai_base_url: String,
    /// Chat completions model used for single-call `ADD`/`UPDATE`/`DELETE` reconciliation.
    pub llm_model: String,
    /// Embedding model producing 1536-dimensional vectors.
    pub embed_model: String,
}

/// Native Rust hybrid memory backend storing compounded facts directly in
/// Postgres `memory.entries` with `pgvector` HNSW + `GIN` `tsvector` indexes.
pub struct PgHybridBackend {
    database: Db,
    entropy: Entropy,
    client: reqwest::Client,
    config: HybridConfig,
    key_source: Arc<dyn HybridKeySource>,
    cooldown: KeyCooldown,
}

impl fmt::Debug for PgHybridBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PgHybridBackend")
            .field("config", &self.config)
            .field("key_source", &self.key_source)
            .finish_non_exhaustive()
    }
}

impl PgHybridBackend {
    /// Constructs a hybrid memory engine over `database` using `client` and `key_source`.
    #[must_use]
    pub fn new(
        database: Db,
        entropy: Entropy,
        client: reqwest::Client,
        config: HybridConfig,
        key_source: Arc<dyn HybridKeySource>,
    ) -> Self {
        Self {
            database,
            entropy,
            client,
            config,
            key_source,
            cooldown: KeyCooldown::default(),
        }
    }

    /// One provider call under `key`, with what its end says about the key
    /// taken in.
    async fn asked<T>(
        &self,
        key: &SecretString,
        call: impl Future<Output = Result<T, BackendError>>,
    ) -> Result<T, BackendError> {
        let answered = call.await;
        self.cooldown.settle(key, Instant::now(), &answered);
        answered
    }

    async fn load_reconcile_candidates(
        &self,
        scope: &MemoryScope,
        api_key: &SecretString,
        turn: &ScrubbedTurn,
        timeout: Duration,
    ) -> Result<Vec<ExistingFact>, BackendError> {
        let query = turn_query_text(turn);
        let related = if query.is_empty() {
            Vec::new()
        } else {
            let embedding = openai::embed_one(&self.client, &self.config, api_key, &query, timeout);
            match self.asked(api_key, embedding).await {
                Ok(embedding) => {
                    store::search_related_facts(
                        &self.database,
                        scope,
                        &query,
                        &embedding,
                        RELATED_FACT_WINDOW,
                    )
                    .await?
                }
                // The extraction asks under the same key next, so it cannot help.
                Err(err) if err.hold().is_some() => return Err(err),
                Err(err) => {
                    log_degraded(MemoryOperation::EmbedReconcile, &err);
                    store::search_related_facts_fts(
                        &self.database,
                        scope,
                        &query,
                        RELATED_FACT_WINDOW,
                    )
                    .await?
                }
            }
        };
        let recent = store::list_facts(&self.database, scope, RECENT_FACT_WINDOW).await?;
        Ok(merge_candidates(related, recent, EXISTING_FACT_WINDOW))
    }

    /// Extracts `turn`'s facts and writes what they change.
    async fn extract(
        &self,
        scope: &MemoryScope,
        api_key: &SecretString,
        turn: &ScrubbedTurn,
        timeout: Duration,
    ) -> Result<(), BackendError> {
        let settled_at = turn.settled_at();
        // Release DB connection BEFORE calling external model endpoints.
        let existing = self
            .load_reconcile_candidates(scope, api_key, turn, timeout)
            .await?;
        let reconciled = openai::reconcile_facts(
            &self.client,
            &self.config,
            api_key,
            &existing,
            turn,
            settled_at,
            timeout,
        );
        let actions = self.asked(api_key, reconciled).await?;
        if actions.is_empty() {
            return Ok(());
        }
        let texts_to_embed = collect_texts(&actions);
        let embedded = openai::embed_batch(
            &self.client,
            &self.config,
            api_key,
            &texts_to_embed,
            timeout,
        );
        let embeddings = self.asked(api_key, embedded).await?;
        let mutations = prepare_mutations(
            &existing,
            actions,
            embeddings,
            (settled_at, turn.is_shared()),
        );
        store::apply_mutations(&self.database, &self.entropy, scope, mutations, settled_at).await
    }
}

#[async_trait]
impl MemoryBackend for PgHybridBackend {
    fn name(&self) -> &'static str {
        "pg_hybrid"
    }

    async fn can_ingest(&self) -> bool {
        matches!(
            self.key_source.api_key().await,
            KeyLookup::Configured(_) | KeyLookup::Failed(_)
        )
    }

    async fn search(
        &self,
        scope: &MemoryScope,
        query: &str,
        limit: usize,
        timeout: Duration,
    ) -> Result<Vec<MemoryHit>, BackendError> {
        async move {
            let trimmed = query.trim();
            if trimmed.is_empty() || limit == 0 {
                return Ok(Vec::new());
            }
            let api_key = match self.key_source.api_key().await {
                KeyLookup::Configured(key) => key,
                KeyLookup::Unconfigured => {
                    return store::search_fts(&self.database, scope, trimmed, limit).await;
                }
                KeyLookup::Failed(reason) => {
                    log_degraded(
                        MemoryOperation::KeyLookup,
                        &BackendError::Unavailable(reason),
                    );
                    return store::search_fts(&self.database, scope, trimmed, limit).await;
                }
            };
            if self.cooldown.wait(&api_key, Instant::now()).is_some() {
                return store::search_fts(&self.database, scope, trimmed, limit).await;
            }
            let embedding =
                openai::embed_one(&self.client, &self.config, &api_key, trimmed, timeout);
            match self.asked(&api_key, embedding).await {
                Ok(embedding) => {
                    store::search_hybrid(&self.database, scope, trimmed, &embedding, limit).await
                }
                Err(err) => {
                    log_degraded(MemoryOperation::EmbedSearch, &err);
                    store::search_fts(&self.database, scope, trimmed, limit).await
                }
            }
        }
        .instrument(tracing::info_span!("memory.search", limit))
        .await
    }

    async fn ingest_turn(
        &self,
        scope: &MemoryScope,
        turn: &ScrubbedTurn,
        timeout: Duration,
    ) -> Result<(), BackendError> {
        async move {
            let api_key = match self.key_source.api_key().await {
                KeyLookup::Configured(key) => key,
                KeyLookup::Unconfigured => {
                    return Err(BackendError::Unavailable(
                        "memory-openai secret bag is absent; retrying queued ingest".to_owned(),
                    ));
                }
                KeyLookup::Failed(reason) => {
                    return Err(BackendError::Unavailable(format!(
                        "memory-openai key lookup failed: {reason}"
                    )));
                }
            };
            if let Some((wait, held)) = self.cooldown.wait(&api_key, Instant::now()) {
                return Err(BackendError::CoolingDown { wait, held });
            }
            self.extract(scope, &api_key, turn, timeout).await
        }
        .instrument(tracing::info_span!("memory.ingest"))
        .await
    }

    async fn purge_fleet(
        &self,
        _workspace_id: &Uuid7,
        _fleet_id: &Uuid7,
    ) -> Result<(), BackendError> {
        // `memory.entries` cascades natively via `ON DELETE CASCADE` on `fleet.fleets`.
        Ok(())
    }

    async fn purge_workspace(&self, _workspace_id: &Uuid7) -> Result<(), BackendError> {
        Ok(())
    }
}

#[cfg(test)]
mod tests;
