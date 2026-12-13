//! Daemon memory search/ingest and remote MCP probe latency histograms
//! reach the exporter in milliseconds under closed, private-data-free labels.

use core::time::Duration;

use af_observability::{
    metrics::{
        declared::{mcp as declared_mcp, memory as declared_memory},
        label::{
            mcp::McpOutcome,
            memory::{MemoryBackendKind, MemoryOpOutcome},
        },
    },
    producers::{mcp, memory},
    semconv,
    test_util::Capture,
};

fn assert_histogram_ms(capture: &Capture, family: &str, labels: &[(&str, &str)], ms: u32) {
    assert_eq!(capture.histogram_count(family, labels), 1);
    assert_eq!(capture.histogram_sum(family, labels), f64::from(ms));
}

#[test]
fn memory_backend_kind_maps_known_and_unknown_names() {
    assert_eq!(
        MemoryBackendKind::of("pg_hybrid"),
        MemoryBackendKind::PgHybrid
    );
    assert_eq!(MemoryBackendKind::of("pg_text"), MemoryBackendKind::PgText);
    assert_eq!(
        MemoryBackendKind::of("custom_vendor"),
        MemoryBackendKind::Other
    );
}

const MEMORY_CASES: &[(MemoryBackendKind, MemoryOpOutcome, u32, u32)] = &[
    (MemoryBackendKind::PgHybrid, MemoryOpOutcome::Ok, 18, 120),
    (
        MemoryBackendKind::PgHybrid,
        MemoryOpOutcome::Timeout,
        500,
        1_500,
    ),
    (
        MemoryBackendKind::PgText,
        MemoryOpOutcome::Unavailable,
        25,
        80,
    ),
    (
        MemoryBackendKind::Other,
        MemoryOpOutcome::Unauthorized,
        12,
        40,
    ),
    (
        MemoryBackendKind::Other,
        MemoryOpOutcome::BadResponse,
        9,
        33,
    ),
];

#[test]
fn memory_search_and_ingest_latency_reach_the_exporter() {
    let capture = Capture::install();
    for &(backend, outcome, search_ms, ingest_ms) in MEMORY_CASES {
        memory::search_observed(
            backend,
            outcome,
            Duration::from_millis(u64::from(search_ms)),
        );
        memory::ingest_observed(
            backend,
            outcome,
            Duration::from_millis(u64::from(ingest_ms)),
        );
        let labels = [
            (semconv::LABEL_BACKEND, backend.as_str()),
            (semconv::LABEL_OUTCOME, outcome.as_str()),
        ];
        assert_histogram_ms(
            &capture,
            declared_memory::MEMORY_SEARCH_MS.wire_name(),
            &labels,
            search_ms,
        );
        assert_histogram_ms(
            &capture,
            declared_memory::MEMORY_INGEST_MS.wire_name(),
            &labels,
            ingest_ms,
        );
    }
}

#[test]
fn mcp_probe_latency_reaches_the_exporter() {
    let capture = Capture::install();

    for (outcome, probe_ms) in [(McpOutcome::Ok, 42), (McpOutcome::Failed, 250)] {
        mcp::probe_observed(outcome, Duration::from_millis(u64::from(probe_ms)));
        let labels = [(semconv::LABEL_OUTCOME, outcome.as_str())];
        assert_histogram_ms(
            &capture,
            declared_mcp::MCP_PROBE_MS.wire_name(),
            &labels,
            probe_ms,
        );
    }
}
