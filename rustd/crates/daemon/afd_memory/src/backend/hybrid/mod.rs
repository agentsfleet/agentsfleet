//! Native Rust hybrid semantic + full-text memory engine over Postgres 19
//! `memory.entries` (`pgvector` HNSW cosine + `GIN` `tsvector` Reciprocal Rank
//! Fusion + single-call fact extraction/reconciliation).

mod openai;
#[cfg(test)]
mod openai_tests;
mod store;

use std::fmt;
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::SecretString;
use afd_db::Db;
use async_trait::async_trait;

use self::openai::{ExistingFact, ReconcileAction};
use self::store::PreparedMutation;
use super::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn, log_degraded};

/// Default OpenAI-compatible base URL for embeddings and fact reconciliation.
pub const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
/// Default lightweight extraction/reconciliation model.
pub const DEFAULT_LLM_MODEL: &str = "gpt-4.1-nano";
/// Default 1536-dimension embedding model matching `memory.entries.embedding`.
pub const DEFAULT_EMBED_MODEL: &str = "text-embedding-3-small";

const EXISTING_FACT_WINDOW: usize = 30;

/// Configuration for [`PgHybridBackend`].
pub struct HybridConfig {
    /// OpenAI-compatible API base URL (e.g. `https://api.openai.com/v1`).
    pub openai_base_url: String,
    /// OpenAI-compatible API key used for embeddings and fact reconciliation.
    pub openai_api_key: SecretString,
    /// Chat completions model used for single-call `ADD`/`UPDATE`/`DELETE` reconciliation.
    pub llm_model: String,
    /// Embedding model producing 1536-dimensional vectors.
    pub embed_model: String,
    /// Deadline for run-start semantic seeding (`Down::Run`).
    pub seed_timeout: Duration,
    /// Deadline for mid-run `memory_recall` queries.
    pub recall_timeout: Duration,
    /// Deadline for async turn-settle extraction and embedding calls.
    pub ingest_timeout: Duration,
}

impl fmt::Debug for HybridConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HybridConfig")
            .field("openai_base_url", &self.openai_base_url)
            .field("openai_api_key", &"[REDACTED]")
            .field("llm_model", &self.llm_model)
            .field("embed_model", &self.embed_model)
            .field("seed_timeout", &self.seed_timeout)
            .field("recall_timeout", &self.recall_timeout)
            .field("ingest_timeout", &self.ingest_timeout)
            .finish()
    }
}

/// Native Rust hybrid memory backend storing compounded facts directly in
/// Postgres `memory.entries` with `pgvector` HNSW + `GIN` `tsvector` indexes.
pub struct PgHybridBackend {
    database: Db,
    entropy: Entropy,
    client: reqwest::Client,
    config: HybridConfig,
}

impl fmt::Debug for PgHybridBackend {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PgHybridBackend")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

impl PgHybridBackend {
    /// Constructs a hybrid memory engine over `database` using `client` for
    /// embeddings and single-call fact reconciliation.
    #[must_use]
    pub const fn new(
        database: Db,
        entropy: Entropy,
        client: reqwest::Client,
        config: HybridConfig,
    ) -> Self {
        Self {
            database,
            entropy,
            client,
            config,
        }
    }
}

#[async_trait]
impl MemoryBackend for PgHybridBackend {
    fn name(&self) -> &'static str {
        "pg_hybrid"
    }

    async fn search(
        &self,
        scope: &MemoryScope,
        query: &str,
        limit: usize,
        timeout: Duration,
    ) -> Result<Vec<MemoryHit>, BackendError> {
        let trimmed = query.trim();
        if trimmed.is_empty() || limit == 0 {
            return Ok(Vec::new());
        }
        match openai::embed_one(&self.client, &self.config, trimmed, timeout).await {
            Ok(embedding) => {
                store::search_hybrid(&self.database, scope, trimmed, &embedding, limit).await
            }
            Err(err) => {
                log_degraded("embed_search", &err);
                store::search_fts(&self.database, scope, trimmed, limit).await
            }
        }
    }

    async fn ingest_turn(
        &self,
        scope: &MemoryScope,
        turn: &ScrubbedTurn,
        timeout: Duration,
    ) -> Result<(), BackendError> {
        // Release DB connection BEFORE calling external model endpoints.
        let existing = store::list_facts(&self.database, scope, EXISTING_FACT_WINDOW).await?;
        let actions =
            openai::reconcile_facts(&self.client, &self.config, &existing, turn, timeout).await?;
        if actions.is_empty() {
            return Ok(());
        }
        let texts_to_embed = collect_texts(&actions);
        let embeddings =
            openai::embed_batch(&self.client, &self.config, &texts_to_embed, timeout).await?;
        let mutations = prepare_mutations(&existing, actions, embeddings, turn.is_shared());
        store::apply_mutations(
            &self.database,
            &self.entropy,
            scope,
            mutations,
            af_core::clock::now(),
        )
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

fn collect_texts(actions: &[ReconcileAction]) -> Vec<String> {
    actions
        .iter()
        .filter_map(|action| match action {
            ReconcileAction::Add { text } | ReconcileAction::Update { text, .. } => {
                Some(text.clone())
            }
            ReconcileAction::Delete { .. } => None,
        })
        .collect()
}

fn prepare_mutations(
    existing: &[ExistingFact],
    actions: Vec<ReconcileAction>,
    embeddings: Vec<String>,
    shared: bool,
) -> Vec<PreparedMutation> {
    let mut embed_iter = embeddings.into_iter();
    let mut out = Vec::with_capacity(actions.len());
    for action in actions {
        match action {
            ReconcileAction::Add { text } => {
                if let Some(embedding) = embed_iter.next() {
                    out.push(PreparedMutation::Insert {
                        content: text,
                        embedding,
                        shared,
                    });
                }
            }
            ReconcileAction::Update { index, text } => {
                let embedding = embed_iter.next();
                if let (Some(fact), Some(embedding)) = (existing.get(index), embedding) {
                    out.push(PreparedMutation::Update {
                        id: fact.id.clone(),
                        content: text,
                        embedding,
                        shared,
                    });
                }
            }
            ReconcileAction::Delete { index } => {
                if let Some(fact) = existing.get(index) {
                    out.push(PreparedMutation::Delete {
                        id: fact.id.clone(),
                    });
                }
            }
        }
    }
    out
}
