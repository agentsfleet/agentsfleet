//! Pluggable semantic memory backend abstraction.
//!
//! Pinned `identity` and `rules` entries and compounded semantic facts all live
//! in Postgres `memory.entries`. Automatic turn-settle extraction, contradiction
//! superseding, and hybrid semantic + full-text recall run behind [`MemoryBackend`]
//! — implemented by [`hybrid::PgHybridBackend`] directly over Postgres `pgvector`
//! + `GIN` and [`pg_text::PgTextBackend`] as a zero-dependency fallback.

pub mod hybrid;
pub mod pg_text;

use std::fmt;
use std::time::Duration;

use af_core::id::Uuid7;
use af_observability::metrics::label::memory::MemoryOpOutcome;
use af_secrets::{Clean, Scrub};
use async_trait::async_trait;
use serde::{Deserialize, Serialize};

/// Event logged whenever an external memory backend times out or degrades.
pub const EVENT_BACKEND_DEGRADED: &str = "memory_backend_degraded";

/// Tenant + fleet scope enforced on every backend read or write.
///
/// The daemon derives `workspace_id` and `fleet_id` from the verified run;
/// callers never supply raw scope strings to the backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryScope {
    /// Workspace identifier enforcing strict tenant isolation.
    pub workspace_id: Uuid7,
    /// Fleet identifier scoping fleet-private facts.
    pub fleet_id: Uuid7,
    /// Whether workspace-shared memories from sibling fleets are included.
    pub include_shared: bool,
}

/// One semantic memory hit returned by a [`MemoryBackend`].
#[derive(Debug, Clone, PartialEq)]
pub struct MemoryHit {
    /// Backend-assigned memory identifier.
    pub id: String,
    /// Extracted memory text.
    pub content: String,
    /// Cosine similarity score (higher is more relevant).
    pub score: f64,
    /// Fleet that wrote the memory, when known.
    pub writer_fleet_id: Option<String>,
    /// Whether the hit is workspace-shared.
    pub shared: bool,
}

/// A settled turn whose user and assistant text passed through [`Scrub`].
///
/// Only constructible via [`Self::scrub`] (or crate-internal deserialization of
/// already-scrubbed rows in `memory.ingest_jobs`), enforcing Invariant 2 at the
/// type level: zero un-scrubbed turn content can reach [`MemoryBackend::ingest_turn`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScrubbedTurn {
    turn_id: Uuid7,
    user_message: Clean<String>,
    assistant_message: Clean<String>,
    shared: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedTurn {
    turn_id: String,
    user_message: String,
    assistant_message: String,
    shared: bool,
}

impl ScrubbedTurn {
    /// Scrubs `user_message` and `assistant_message` through `scrub`, returning
    /// the only value [`MemoryBackend::ingest_turn`] accepts.
    #[must_use]
    pub fn scrub(
        turn_id: Uuid7,
        scrub: &Scrub,
        user_message: String,
        assistant_message: String,
        shared: bool,
    ) -> Self {
        Self {
            turn_id,
            user_message: scrub.clean(user_message),
            assistant_message: scrub.clean(assistant_message),
            shared,
        }
    }

    /// Turn identifier associated with this settled exchange.
    #[must_use]
    pub const fn turn_id(&self) -> &Uuid7 {
        &self.turn_id
    }

    /// Scrubbed user input text.
    #[must_use]
    pub fn user_message(&self) -> &str {
        self.user_message.as_str()
    }

    /// Scrubbed assistant output text.
    #[must_use]
    pub fn assistant_message(&self) -> &str {
        self.assistant_message.as_str()
    }

    /// Whether extracted facts should be marked workspace-shared.
    #[must_use]
    pub const fn is_shared(&self) -> bool {
        self.shared
    }

    pub(crate) fn to_persisted_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&PersistedTurn {
            turn_id: self.turn_id.as_str().to_owned(),
            user_message: self.user_message.as_str().to_owned(),
            assistant_message: self.assistant_message.as_str().to_owned(),
            shared: self.shared,
        })
    }

    pub(crate) fn from_persisted_json(raw: &str) -> Result<Self, BackendError> {
        let parsed: PersistedTurn = serde_json::from_str(raw)
            .map_err(|err| BackendError::BadResponse(format!("corrupt ingest payload: {err}")))?;
        let turn_id = Uuid7::parse(&parsed.turn_id)
            .map_err(|err| BackendError::BadResponse(format!("corrupt ingest turn_id: {err}")))?;
        // Pass through an empty scrub so NUL bytes are still guaranteed absent
        // and the `Clean<String>` invariant stays sealed inside `af_secrets`.
        let empty = Scrub::of(std::iter::empty::<(String, &str)>())
            .map_err(|err| BackendError::BadResponse(format!("scrub init failed: {err}")))?;
        Ok(Self {
            turn_id,
            user_message: empty.clean(parsed.user_message),
            assistant_message: empty.clean(parsed.assistant_message),
            shared: parsed.shared,
        })
    }
}

/// Failure modes returned by a [`MemoryBackend`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BackendError {
    /// Call exceeded its per-operation deadline.
    Timeout,
    /// Backend was unreachable or answered 5xx / 429.
    Unavailable(String),
    /// Backend rejected our API key (401/403).
    Unauthorized,
    /// Backend answered with malformed JSON or 4xx client error.
    BadResponse(String),
}

impl BackendError {
    /// Stable low-cardinality code recorded on `memory_backend_degraded` logs.
    #[must_use]
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Timeout => "timeout",
            Self::Unavailable(_) => "unavailable",
            Self::Unauthorized => "unauthorized",
            Self::BadResponse(_) => "bad_response",
        }
    }

    /// Whether an async ingest job should retry after this failure.
    #[must_use]
    pub const fn is_retryable(&self) -> bool {
        matches!(self, Self::Timeout | Self::Unavailable(_))
    }

    /// Closed telemetry outcome label matching this failure mode.
    #[must_use]
    pub const fn metric_outcome(&self) -> MemoryOpOutcome {
        match self {
            Self::Timeout => MemoryOpOutcome::Timeout,
            Self::Unavailable(_) => MemoryOpOutcome::Unavailable,
            Self::Unauthorized => MemoryOpOutcome::Unauthorized,
            Self::BadResponse(_) => MemoryOpOutcome::BadResponse,
        }
    }
}

impl fmt::Display for BackendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Timeout => f.write_str("memory backend timed out"),
            Self::Unavailable(detail) => write!(f, "memory backend unavailable: {detail}"),
            Self::Unauthorized => f.write_str("memory backend rejected credentials"),
            Self::BadResponse(detail) => write!(f, "memory backend bad response: {detail}"),
        }
    }
}

impl std::error::Error for BackendError {}

/// Pluggable semantic memory backend behind [`crate::Memories`].
#[async_trait]
pub trait MemoryBackend: Send + Sync + fmt::Debug {
    /// Short backend name emitted in operator logs (`"pg_hybrid"`, `"pg_text"`).
    fn name(&self) -> &'static str;

    /// Whether this backend is currently configured to extract settled turns.
    async fn can_ingest(&self) -> bool {
        true
    }

    /// Semantic search strictly scoped to `scope`.
    async fn search(
        &self,
        scope: &MemoryScope,
        query: &str,
        limit: usize,
        timeout: Duration,
    ) -> Result<Vec<MemoryHit>, BackendError>;

    /// Extracts and reconciles facts from a secret-scrubbed settled turn.
    async fn ingest_turn(
        &self,
        scope: &MemoryScope,
        turn: &ScrubbedTurn,
        timeout: Duration,
    ) -> Result<(), BackendError>;

    /// Deletes every backend row belonging to one fleet in `workspace_id`.
    async fn purge_fleet(&self, workspace_id: &Uuid7, fleet_id: &Uuid7)
    -> Result<(), BackendError>;

    /// Deletes every backend row belonging to `workspace_id`.
    async fn purge_workspace(&self, workspace_id: &Uuid7) -> Result<(), BackendError>;
}

/// Logs degraded external backend operations without ever emitting credentials or payloads.
pub fn log_degraded(operation: &'static str, error: &BackendError) {
    let (error_code, event) = (error.code(), EVENT_BACKEND_DEGRADED);
    tracing::warn!(operation, error_code, event);
}

#[cfg(test)]
mod tests {
    #![expect(
        clippy::expect_used,
        reason = "unit tests assert invariants by panicking"
    )]
    use super::*;

    #[test]
    fn should_scrub_secrets_before_backend_ingest() {
        let secret_val = "live-secret-token-xyz-987654";
        let scrub = Scrub::of([("stripe_key".to_owned(), secret_val)]).expect("scrub builds");
        let turn_id = Uuid7::parse("01912d4e-8f2a-7c3b-9d1e-4a5b6c7d8e9f").expect("uuid7");
        let scrubbed = ScrubbedTurn::scrub(
            turn_id,
            &scrub,
            format!("Please rotate key {secret_val} in staging."),
            format!("Rotated {secret_val} and updated eu-west."),
            false,
        );
        assert!(!scrubbed.user_message().contains(secret_val));
        assert!(!scrubbed.assistant_message().contains(secret_val));
        assert!(scrubbed.user_message().contains("«secret:stripe_key»"));
        assert!(scrubbed.assistant_message().contains("«secret:stripe_key»"));

        let wire = scrubbed.to_persisted_json().expect("serializes");
        assert!(!wire.contains(secret_val));
        let roundtrip = ScrubbedTurn::from_persisted_json(&wire).expect("deserializes");
        assert_eq!(roundtrip.user_message(), scrubbed.user_message());
        assert_eq!(roundtrip.assistant_message(), scrubbed.assistant_message());
        assert_eq!(ScrubbedTurn::from_persisted_json("not-json").ok(), None);
        assert_eq!(
            ScrubbedTurn::from_persisted_json(
                r#"{"turn_id":"bad","user_message":"u","assistant_message":"a","shared":false}"#
            )
            .ok(),
            None
        );
    }

    #[test]
    fn backend_error_codes_retryability_and_metric_outcomes() {
        for (err, code, retryable, metric_outcome) in [
            (
                BackendError::Timeout,
                "timeout",
                true,
                MemoryOpOutcome::Timeout,
            ),
            (
                BackendError::Unavailable("down".into()),
                "unavailable",
                true,
                MemoryOpOutcome::Unavailable,
            ),
            (
                BackendError::Unauthorized,
                "unauthorized",
                false,
                MemoryOpOutcome::Unauthorized,
            ),
            (
                BackendError::BadResponse("bad".into()),
                "bad_response",
                false,
                MemoryOpOutcome::BadResponse,
            ),
        ] {
            assert_eq!(err.code(), code);
            assert_eq!(err.is_retryable(), retryable);
            assert_eq!(err.metric_outcome(), metric_outcome);
            assert_ne!(err.to_string(), "");
            log_degraded("unit_test", &err);
        }
    }
}
