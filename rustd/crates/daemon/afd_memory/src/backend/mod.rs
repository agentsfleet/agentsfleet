//! Pluggable semantic memory backend abstraction.
//!
//! Pinned `identity` and `rules` entries and compounded semantic facts all live
//! in Postgres `memory.entries`. Automatic turn-settle extraction, contradiction
//! superseding, and hybrid semantic + full-text recall run behind [`MemoryBackend`]
//! — implemented by [`hybrid::PgHybridBackend`] directly over Postgres `pgvector`
//! + `GIN` and [`pg_text::PgTextBackend`] as a zero-dependency fallback.

mod degraded;
mod failure;
pub mod hybrid;
pub mod pg_text;

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use af_core::id::Uuid7;
use af_secrets::{Clean, Scrub};
use async_trait::async_trait;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

pub use self::degraded::{EVENT_BACKEND_DEGRADED, log_degraded};
pub use self::failure::{BackendError, Held};
pub(crate) use self::failure::{KEY_COOLDOWN, known_provider_code};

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
    /// Only the worker can attach the current claim. Never persisted in the payload.
    claim: Option<IngestClaim>,
    /// What the fleet's facts said that were forgotten while the turn waited.
    forgotten: Vec<Clean<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IngestClaim {
    job_id: Uuid7,
    claimed_at: Timestamp,
    settled_at: Timestamp,
}

#[derive(Debug, Serialize, Deserialize)]
struct PersistedTurn {
    turn_id: String,
    user_message: String,
    assistant_message: String,
    shared: bool,
    /// Empty for a new turn; `ingest/sql/tell_forgotten.sql` adds to it.
    forgotten: Vec<String>,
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
            claim: None,
            forgotten: Vec::new(),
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

    /// A queued turn keeps its original date and the claim that permits its writes.
    #[must_use]
    pub(crate) fn claimed(
        mut self,
        job_id: Uuid7,
        claimed_at: Timestamp,
        settled_at: Timestamp,
    ) -> Self {
        self.claim = Some(IngestClaim {
            job_id,
            claimed_at,
            settled_at,
        });
        self
    }

    /// The same turn, its facts kept to its own fleet.
    #[must_use]
    pub(crate) const fn kept_private(mut self) -> Self {
        self.shared = false;
        self
    }

    /// What the fleet's facts said that were forgotten since the turn settled.
    pub(crate) fn forgotten(&self) -> impl Iterator<Item = &str> {
        self.forgotten.iter().map(|text| text.as_str())
    }

    /// When the turn settled: now, unless it waited in the queue.
    pub(crate) fn settled_at(&self) -> Timestamp {
        self.claim
            .as_ref()
            .map_or_else(af_core::clock::now, |claim| claim.settled_at)
    }

    pub(crate) fn to_persisted_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&PersistedTurn {
            turn_id: self.turn_id.as_str().to_owned(),
            user_message: self.user_message.as_str().to_owned(),
            assistant_message: self.assistant_message.as_str().to_owned(),
            shared: self.shared,
            forgotten: self.forgotten().map(str::to_owned).collect(),
        })
    }

    pub(crate) fn from_persisted_json(raw: &str) -> Result<Self, BackendError> {
        let parsed: PersistedTurn =
            serde_json::from_str(raw).map_err(|err| BackendError::Decode(Arc::new(err)))?;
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
            claim: None,
            forgotten: parsed
                .forgotten
                .into_iter()
                .map(|text| empty.clean(text))
                .collect(),
        })
    }
}

/// The most provider calls one [`MemoryBackend::ingest_turn`] makes, one after
/// another: embed the turn, extract its facts, embed what they say.
///
/// [`crate::IngestWorker`] holds a claimed turn for as long as this many calls
/// may take, so a backend that makes more would have its turn taken by another
/// replica while it still works, and paid for twice.
pub const INGEST_CALLS: u32 = 3;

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

    /// Extracts and reconciles facts from a secret-scrubbed settled turn, in
    /// at most [`INGEST_CALLS`] provider calls that each take no longer
    /// than `timeout`.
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

#[cfg(test)]
#[path = "mod_tests.rs"]
mod tests;
