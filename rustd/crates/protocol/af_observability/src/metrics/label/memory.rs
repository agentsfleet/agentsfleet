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
