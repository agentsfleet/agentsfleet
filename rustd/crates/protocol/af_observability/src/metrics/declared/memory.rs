//! What a fleet remembered, and what this process is holding.
//!
//! The memory families count a fleet's own recall — what was captured, what a
//! load window carried, what a cap evicted — and beside them sit the
//! process-level readings: resident memory, and the bytes a sensitive request
//! or response had erased from it.

use crate::metrics::family::{CounterKind, Declared, GaugeKind, HistogramKind};

/// Durable-memory write volume.
pub const MEMORY_ENTRIES_CAPTURED_TOTAL: Declared<CounterKind> =
    Declared::new("agentsfleet_memory_entries_captured_total");

/// Memory writes failing.
pub const MEMORY_PUSH_FAILURES_TOTAL: Declared<CounterKind> =
    Declared::new("agentsfleet_memory_push_failures_total");

/// Load window fill.
pub const MEMORY_LOAD_WINDOW_ENTRIES: Declared<GaugeKind> =
    Declared::new("agentsfleet_memory_load_window_entries");

/// Load overflow (entries).
pub const MEMORY_LOAD_DROPPED_ENTRIES_TOTAL: Declared<CounterKind> =
    Declared::new("agentsfleet_memory_load_dropped_entries_total");

/// Load overflow (bytes).
pub const MEMORY_LOAD_DROPPED_BYTES_TOTAL: Declared<CounterKind> =
    Declared::new("agentsfleet_memory_load_dropped_bytes_total");

/// Captures lost to validation.
pub const MEMORY_CAPTURE_SKIPPED_TOTAL: Declared<CounterKind> =
    Declared::new("agentsfleet_memory_capture_skipped_total");

/// Searches finding nothing.
pub const MEMORY_SEARCH_ZERO_HITS_TOTAL: Declared<CounterKind> =
    Declared::new("agentsfleet_memory_search_zero_hits_total");

/// Memory operations that fell back or failed on their backend.
pub const MEMORY_BACKEND_DEGRADED_TOTAL: Declared<CounterKind> =
    Declared::new("agentsfleet_memory_backend_degraded_total");

/// Settled turns still queued after a failed memory save.
pub const MEMORY_UNSAVED_TURNS: Declared<GaugeKind> =
    Declared::new("agentsfleet_memory_unsaved_turns");

/// When a turn's memory was last saved, as Unix seconds.
pub const MEMORY_LAST_SAVE_SECONDS: Declared<GaugeKind> =
    Declared::new("agentsfleet_memory_last_save_seconds");

/// When a turn's memory last failed to save, as Unix seconds.
pub const MEMORY_LAST_FAILED_SAVE_SECONDS: Declared<GaugeKind> =
    Declared::new("agentsfleet_memory_last_failed_save_seconds");

/// Semantic memory backend search latency in milliseconds.
pub const MEMORY_SEARCH_MS: Declared<HistogramKind> = Declared::new("agentsfleet.memory.search_ms");

/// Async turn-settle memory extraction and reconciliation latency in milliseconds.
pub const MEMORY_INGEST_MS: Declared<HistogramKind> = Declared::new("agentsfleet.memory.ingest_ms");

/// Process RSS.
pub const PROCESS_RESIDENT_MEMORY_BYTES: Declared<GaugeKind> =
    Declared::new("agentsfleet_process_resident_memory_bytes");
