//! Native Rust hybrid semantic + full-text memory engine over Postgres 19
//! `memory.entries` (`pgvector` HNSW cosine + `GIN` `tsvector` Reciprocal Rank
//! Fusion + single-call fact extraction/reconciliation).

mod keys;
mod openai;
#[cfg(test)]
mod openai_tests;
mod store;

use std::collections::HashSet;
use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use af_crypto::secret::SecretString;
use afd_db::Db;
use async_trait::async_trait;
use tracing::Instrument as _;

pub use self::keys::{HybridKeySource, KeyLookup, StaticKeySource};

use self::openai::{ExistingFact, ReconcileAction};
use self::store::PreparedMutation;
use super::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn, log_degraded};

/// Default OpenAI-compatible base URL for embeddings and fact reconciliation.
pub const DEFAULT_OPENAI_BASE_URL: &str = "https://api.openai.com/v1";
/// Default lightweight extraction/reconciliation model.
pub const DEFAULT_LLM_MODEL: &str = "gpt-5.4-nano";
/// Default 1536-dimension embedding model matching `memory.entries.embedding`.
pub const DEFAULT_EMBED_MODEL: &str = "text-embedding-3-small";
/// Platform administrator workspace vault bag name holding `api_key`.
pub const VAULT_BAG_NAME: &str = "memory-openai";

const EXISTING_FACT_WINDOW: usize = 30;
const RELATED_FACT_WINDOW: usize = 15;
const RECENT_FACT_WINDOW: usize = 15;
const TURN_QUERY_MAX_BYTES: usize = 2_000;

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
        }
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
            match openai::embed_one(&self.client, &self.config, api_key, &query, timeout).await {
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
                Err(err) => {
                    log_degraded("embed_reconcile", &err);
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
                    log_degraded("key_lookup", &BackendError::Unavailable(reason));
                    return store::search_fts(&self.database, scope, trimmed, limit).await;
                }
            };
            match openai::embed_one(&self.client, &self.config, &api_key, trimmed, timeout).await {
                Ok(embedding) => {
                    store::search_hybrid(&self.database, scope, trimmed, &embedding, limit).await
                }
                Err(err) => {
                    log_degraded("embed_search", &err);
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
            // Release DB connection BEFORE calling external model endpoints.
            let existing = self
                .load_reconcile_candidates(scope, &api_key, turn, timeout)
                .await?;
            let actions = openai::reconcile_facts(
                &self.client,
                &self.config,
                &api_key,
                &existing,
                turn,
                timeout,
            )
            .await?;
            if actions.is_empty() {
                return Ok(());
            }
            let texts_to_embed = collect_texts(&actions);
            let embeddings = openai::embed_batch(
                &self.client,
                &self.config,
                &api_key,
                &texts_to_embed,
                timeout,
            )
            .await?;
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

fn turn_query_text(turn: &ScrubbedTurn) -> String {
    let mut combined = String::new();
    let user = turn.user_message().trim();
    let assistant = turn.assistant_message().trim();
    if !user.is_empty() {
        combined.push_str(user);
    }
    if !assistant.is_empty() {
        if !combined.is_empty() {
            combined.push(' ');
        }
        combined.push_str(assistant);
    }
    if combined.len() <= TURN_QUERY_MAX_BYTES {
        return combined;
    }
    let mut end = TURN_QUERY_MAX_BYTES;
    while end > 0 && !combined.is_char_boundary(end) {
        end -= 1;
    }
    combined.truncate(end);
    combined
}

fn merge_candidates(
    related: Vec<ExistingFact>,
    recent: Vec<ExistingFact>,
    limit: usize,
) -> Vec<ExistingFact> {
    let mut seen = HashSet::with_capacity(limit);
    let mut out = Vec::with_capacity(limit);
    for fact in related.into_iter().chain(recent) {
        if out.len() >= limit {
            break;
        }
        if seen.insert(fact.id.clone()) {
            out.push(fact);
        }
    }
    out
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

#[cfg(test)]
mod tests;
