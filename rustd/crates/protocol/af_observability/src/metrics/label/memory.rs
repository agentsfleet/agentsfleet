//! Closed label sets for semantic memory latency histograms.

use super::closed_set;

closed_set! {
    /// Semantic memory backend implementation that served an operation.
    MemoryBackendKind {
        /// Native Postgres hybrid vector + full-text backend.
        PgHybrid => "pg_hybrid",
        /// Zero-dependency Postgres text fallback backend.
        PgText => "pg_text",
        /// Any other backend implementation, folded to preserve bounded cardinality.
        Other => "_other",
    }
}

impl MemoryBackendKind {
    /// Normalizes a runtime backend name into the closed label set.
    #[must_use]
    pub fn of(name: &str) -> Self {
        match name {
            "pg_hybrid" => Self::PgHybrid,
            "pg_text" => Self::PgText,
            _ => Self::Other,
        }
    }
}

closed_set! {
    /// Outcome of a semantic memory search or async ingest operation.
    MemoryOpOutcome {
        /// Operation completed without error.
        Ok => "ok",
        /// Operation exceeded its configured deadline.
        Timeout => "timeout",
        /// Backend or upstream dependency was unreachable or returned 5xx/429.
        Unavailable => "unavailable",
        /// Backend rejected credentials (401/403).
        Unauthorized => "unauthorized",
        /// Backend returned malformed or rejected payload.
        BadResponse => "bad_response",
    }
}

closed_set! {
    /// Which memory operation fell back or failed on its backend.
    MemoryOperation {
        /// A model's recall during a run.
        Recall => "recall",
        /// The embedding a search ranks by.
        EmbedSearch => "embed_search",
        /// The embedding that finds the facts a turn may change.
        EmbedReconcile => "embed_reconcile",
        /// The provider key's read from the vault.
        KeyLookup => "key_lookup",
        /// A settled turn's extraction into facts.
        Ingest => "ingest",
        /// A queued turn's read back from its row.
        IngestDecode => "ingest_decode",
        /// A deleted fleet's erasure.
        PurgeFleet => "purge_fleet",
        /// A deleted workspace's erasure.
        PurgeWorkspace => "purge_workspace",
    }
}

closed_set! {
    /// Class of the HTTP status the memory model's provider refused with.
    HttpStatusClass {
        /// The provider refused the request.
        Client => "4xx",
        /// The provider failed.
        Server => "5xx",
        /// No status arrived, or the failure was not the provider's.
        None => "none",
    }
}

impl HttpStatusClass {
    /// The class of a refusal's `status`, when one arrived.
    #[must_use]
    pub const fn of(status: Option<u16>) -> Self {
        match status {
            Some(400..=499) => Self::Client,
            Some(500..=599) => Self::Server,
            _ => Self::None,
        }
    }
}

closed_set! {
    /// Why the memory model's provider refused, as an operator acts on it.
    MemoryProviderCode {
        /// The account has no credit left.
        InsufficientQuota => "insufficient_quota",
        /// Too many requests for now.
        RateLimited => "rate_limited",
        /// The key was refused.
        Auth => "auth",
        /// No answer arrived in time.
        Timeout => "timeout",
        /// Any other failure.
        Other => "other",
    }
}
