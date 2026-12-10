//! HTTP client for self-hosted Mem0 backed by Postgres `pgvector` (`M269_001`).

use std::sync::Arc;
use std::time::{Duration, Instant};

use af_core::id::Uuid7;
use af_crypto::secret::SecretString;
use async_trait::async_trait;
use http::header::{CONTENT_TYPE, HeaderName, HeaderValue};
use serde::{Deserialize, Serialize};

use super::{BackendError, MemoryBackend, MemoryHit, MemoryScope, ScrubbedTurn};

const HEADER_API_KEY: HeaderName = HeaderName::from_static("x-api-key");
const CONTENT_TYPE_JSON: &str = "application/json";
const PURGE_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_SEED_TIMEOUT: Duration = Duration::from_millis(500);
const DEFAULT_RECALL_TIMEOUT: Duration = Duration::from_secs(3);
const DEFAULT_INGEST_TIMEOUT: Duration = Duration::from_secs(15);

/// Runtime configuration for [`Mem0HttpBackend`].
#[derive(Debug)]
pub struct Mem0Config {
    /// Base URL of the self-hosted Mem0 instance (e.g. `http://agentsfleet-mem0-dev.internal:8888`).
    pub base_url: String,
    /// Shared API token sent in `X-API-Key` (`op://ZMB_CD_*/mem0/credential`).
    pub api_key: Option<SecretString>,
    /// Deadline for run-start semantic seeding (`Down::Run`).
    pub seed_timeout: Duration,
    /// Deadline for mid-run `memory_recall` queries.
    pub recall_timeout: Duration,
    /// Deadline for async turn-settle extraction calls.
    pub ingest_timeout: Duration,
}

impl Mem0Config {
    /// Creates a configuration with the standard `M269_001` timeout bounds.
    #[must_use]
    pub fn new(base_url: impl Into<String>, api_key: Option<SecretString>) -> Self {
        Self {
            base_url: base_url.into(),
            api_key,
            seed_timeout: DEFAULT_SEED_TIMEOUT,
            recall_timeout: DEFAULT_RECALL_TIMEOUT,
            ingest_timeout: DEFAULT_INGEST_TIMEOUT,
        }
    }
}

/// [`MemoryBackend`] talking to self-hosted Mem0 over HTTP.
#[derive(Debug, Clone)]
pub struct Mem0HttpBackend {
    http: reqwest::Client,
    base_url: String,
    api_key: Option<Arc<SecretString>>,
}

impl Mem0HttpBackend {
    /// Creates a client bound to `config.base_url` over the shared `reqwest::Client`.
    #[must_use]
    pub fn new(http: reqwest::Client, config: Mem0Config) -> Self {
        Self {
            http,
            base_url: config.base_url.trim_end_matches('/').to_owned(),
            api_key: config.api_key.map(Arc::new),
        }
    }

    fn apply_auth(&self, req: reqwest::RequestBuilder) -> reqwest::RequestBuilder {
        let Some(key) = self.api_key.as_ref() else {
            return req;
        };
        let Ok(mut value) = HeaderValue::from_str(key.expose()) else {
            return req;
        };
        value.set_sensitive(true);
        req.header(HEADER_API_KEY, value)
    }

    async fn send_json<T: Serialize + Sync>(
        &self,
        path: &str,
        body: &T,
        timeout: Duration,
    ) -> Result<String, BackendError> {
        let bytes = serde_json::to_vec(body)
            .map_err(|err| BackendError::BadResponse(format!("encode request: {err}")))?;
        let url = format!("{}{path}", self.base_url);
        let req = self
            .apply_auth(self.http.post(url))
            .header(CONTENT_TYPE, CONTENT_TYPE_JSON)
            .timeout(timeout)
            .body(bytes);
        let response = tokio::time::timeout(timeout, req.send())
            .await
            .map_err(|_elapsed| BackendError::Timeout)?
            .map_err(|err| classify_transport(&err))?;
        read_body(response).await
    }
}

fn classify_transport(err: &reqwest::Error) -> BackendError {
    if err.is_timeout() {
        BackendError::Timeout
    } else {
        BackendError::Unavailable(err.to_string())
    }
}

async fn read_body(response: reqwest::Response) -> Result<String, BackendError> {
    let status = response.status().as_u16();
    let text = response
        .text()
        .await
        .map_err(|err| BackendError::Unavailable(err.to_string()))?;
    match status {
        200..=299 => Ok(text),
        401 | 403 => Err(BackendError::Unauthorized),
        429 | 500..=599 => Err(BackendError::Unavailable(format!("http {status}"))),
        _ => Err(BackendError::BadResponse(format!("http {status}"))),
    }
}

#[derive(Serialize)]
struct SearchBody<'a> {
    query: &'a str,
    user_id: &'a str,
    agent_id: &'a str,
    include_shared: bool,
    limit: usize,
}

#[derive(Deserialize)]
struct SearchResponse {
    #[serde(default)]
    results: Vec<SearchRow>,
}

#[derive(Deserialize)]
struct SearchRow {
    #[serde(default)]
    id: String,
    #[serde(default)]
    memory: String,
    #[serde(default)]
    score: f64,
    #[serde(default)]
    agent_id: Option<String>,
    #[serde(default)]
    visibility: Option<String>,
}

#[derive(Serialize)]
struct IngestMessage<'a> {
    role: &'a str,
    content: &'a str,
}

#[derive(Serialize)]
struct IngestMetadata<'a> {
    turn_id: &'a str,
    visibility: &'a str,
}

#[derive(Serialize)]
struct IngestBody<'a> {
    messages: Vec<IngestMessage<'a>>,
    user_id: &'a str,
    agent_id: &'a str,
    metadata: IngestMetadata<'a>,
}

#[async_trait]
impl MemoryBackend for Mem0HttpBackend {
    fn name(&self) -> &'static str {
        "mem0"
    }

    async fn search(
        &self,
        scope: &MemoryScope,
        query: &str,
        limit: usize,
        timeout: Duration,
    ) -> Result<Vec<MemoryHit>, BackendError> {
        let started = Instant::now();
        let body = SearchBody {
            query,
            user_id: scope.workspace_id.as_str(),
            agent_id: scope.fleet_id.as_str(),
            include_shared: scope.include_shared,
            limit: limit.clamp(1, 50),
        };
        let raw = self.send_json("/memories/search", &body, timeout).await?;
        let parsed: SearchResponse = serde_json::from_str(&raw)
            .map_err(|err| BackendError::BadResponse(format!("decode search response: {err}")))?;
        let hits: Vec<MemoryHit> = parsed
            .results
            .into_iter()
            .filter(|row| !row.memory.trim().is_empty())
            .map(|row| MemoryHit {
                id: row.id,
                content: row.memory,
                score: row.score,
                writer_fleet_id: row.agent_id,
                shared: row.visibility.as_deref() == Some("shared"),
            })
            .collect();
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let hit_count = hits.len();
        tracing::info!(
            backend = "mem0",
            duration_ms,
            hit_count,
            "agentsfleet.memory.search_ms" = duration_ms,
            event = "memory_backend_search",
            "memory backend search completed"
        );
        Ok(hits)
    }

    async fn ingest_turn(
        &self,
        scope: &MemoryScope,
        turn: &ScrubbedTurn,
        timeout: Duration,
    ) -> Result<(), BackendError> {
        let started = Instant::now();
        let mut messages = Vec::with_capacity(2);
        if !turn.user_message().trim().is_empty() {
            messages.push(IngestMessage {
                role: "user",
                content: turn.user_message(),
            });
        }
        if !turn.assistant_message().trim().is_empty() {
            messages.push(IngestMessage {
                role: "assistant",
                content: turn.assistant_message(),
            });
        }
        if messages.is_empty() {
            return Ok(());
        }
        let body = IngestBody {
            messages,
            user_id: scope.workspace_id.as_str(),
            agent_id: scope.fleet_id.as_str(),
            metadata: IngestMetadata {
                turn_id: turn.turn_id().as_str(),
                visibility: if turn.is_shared() { "shared" } else { "fleet" },
            },
        };
        let outcome = self.send_json("/memories", &body, timeout).await;
        let duration_ms = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
        let outcome_label = if outcome.is_ok() { "ok" } else { "error" };
        tracing::info!(
            backend = "mem0",
            duration_ms,
            outcome = outcome_label,
            "agentsfleet.memory.ingest_ms" = duration_ms,
            event = "memory_backend_ingest",
            "memory backend ingest finished"
        );
        outcome.map(|_| ())
    }

    async fn purge_fleet(
        &self,
        workspace_id: &Uuid7,
        fleet_id: &Uuid7,
    ) -> Result<(), BackendError> {
        let url = format!(
            "{}/memories?user_id={}&agent_id={}",
            self.base_url,
            workspace_id.as_str(),
            fleet_id.as_str()
        );
        let req = self
            .apply_auth(self.http.delete(url))
            .timeout(PURGE_TIMEOUT);
        let response = tokio::time::timeout(PURGE_TIMEOUT, req.send())
            .await
            .map_err(|_elapsed| BackendError::Timeout)?
            .map_err(|err| classify_transport(&err))?;
        read_body(response).await.map(|_| ())
    }

    async fn purge_workspace(&self, workspace_id: &Uuid7) -> Result<(), BackendError> {
        let url = format!(
            "{}/memories?user_id={}",
            self.base_url,
            workspace_id.as_str()
        );
        let req = self
            .apply_auth(self.http.delete(url))
            .timeout(PURGE_TIMEOUT);
        let response = tokio::time::timeout(PURGE_TIMEOUT, req.send())
            .await
            .map_err(|_elapsed| BackendError::Timeout)?
            .map_err(|err| classify_transport(&err))?;
        read_body(response).await.map(|_| ())
    }
}
