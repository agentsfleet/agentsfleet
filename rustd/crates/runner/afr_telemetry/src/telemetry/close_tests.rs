//! Bounded shutdown tests for `Telemetry::close` and `Telemetry::close_within`.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::time::{Duration, Instant};

use af_core::env::MapEnv;
use af_core::test_util::trace;
use af_observability::semconv::RUNNER_SCOPE_NAME;
use af_otlp::{OTEL_ENDPOINT_KNOB, OTEL_TIMEOUT_KNOB};
use tracing_subscriber::layer::SubscriberExt as _;

use super::{EVENT_CLOSE_TIMED_OUT, Telemetry};
use crate::endpoint::Endpoint;

/// The runner's root span, as the supervisor names it.
const RUN: &str = "runner.run";

/// A collector that refuses every connection promptly.
const REFUSING: &str = "http://127.0.0.1:1";

fn installed(pairs: &[(&'static str, &str)]) -> Telemetry {
    let endpoint = Endpoint::from_env(&MapEnv::from_pairs(pairs.iter().copied()))
        .expect("every knob reads")
        .expect("an endpoint is configured");
    Telemetry::install(&endpoint).expect("the pipeline builds")
}

/// Closing against a collector that never answers stops waiting at its
/// budget and says so, rather than holding the runner's exit for as long as
/// the export timeout allows.
#[test]
fn closing_against_a_silent_collector_stops_at_its_budget() {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("a port to never answer on");
    let address = silent.local_addr().expect("the port it took");
    let endpoint = format!("http://{address}");
    let telemetry = installed(&[
        (OTEL_ENDPOINT_KNOB, &endpoint),
        (OTEL_TIMEOUT_KNOB, "60000"),
    ]);
    let subscriber = tracing_subscriber::registry().with(telemetry.layer());
    tracing::subscriber::with_default(subscriber, || {
        tracing::info_span!(target: RUNNER_SCOPE_NAME, RUN).in_scope(|| {});
    });

    let capture = trace::Capture::install();
    let started = Instant::now();
    telemetry.close_within(Duration::from_millis(200));

    assert!(
        started.elapsed() < Duration::from_secs(10),
        "the close returned at its budget, not at the export timeout the knob set"
    );
    assert_eq!(
        capture.only(EVENT_CLOSE_TIMED_OUT).field("budget_ms"),
        Some("200")
    );
    assert_eq!(
        capture.only(EVENT_CLOSE_TIMED_OUT).field("error_code"),
        Some(af_core::error_code::INTERNAL_OPERATION_FAILED.as_str())
    );
}

/// `Telemetry::close()` honours `shutdown_flush_timeout_seconds` from the
/// pipeline settings, separately from `export_timeout_seconds`.
#[test]
fn closing_uses_configured_shutdown_flush_timeout_not_export_timeout() {
    let silent = std::net::TcpListener::bind("127.0.0.1:0").expect("a port to never answer on");
    let address = silent.local_addr().expect("the port it took");
    let endpoint_url = format!("http://{address}");
    let pipeline = garde::Unvalidated::new(af_otlp::PipelineSettings {
        export_timeout_seconds: Some(60),
        shutdown_flush_timeout_seconds: 1,
        ..af_otlp::PipelineSettings::default()
    })
    .validate()
    .expect("valid pipeline settings");
    let endpoint = Endpoint::from_env(&MapEnv::from_pairs([(
        OTEL_ENDPOINT_KNOB,
        endpoint_url.as_str(),
    )]))
    .expect("every knob reads")
    .expect("an endpoint is configured")
    .with_pipeline(&pipeline);
    let telemetry = Telemetry::install(&endpoint).expect("the pipeline builds");
    assert_eq!(telemetry.close_within, Duration::from_secs(1));
    let subscriber = tracing_subscriber::registry().with(telemetry.layer());
    tracing::subscriber::with_default(subscriber, || {
        tracing::info_span!(target: RUNNER_SCOPE_NAME, RUN).in_scope(|| {});
    });

    let capture = trace::Capture::install();
    let started = Instant::now();
    telemetry.close();

    assert!(
        started.elapsed() < Duration::from_secs(10),
        "close stopped at shutdown_flush_timeout_seconds (1s), not export_timeout_seconds (60s)"
    );
    assert_eq!(
        capture.only(EVENT_CLOSE_TIMED_OUT).field("budget_ms"),
        Some("1000")
    );
}

/// Closing against a collector that refuses at once finishes inside the
/// budget, with nothing to report.
#[test]
fn closing_against_a_refusing_collector_finishes_quietly() {
    let telemetry = installed(&[(OTEL_ENDPOINT_KNOB, REFUSING)]);

    let capture = trace::Capture::install();
    telemetry.close();

    assert!(
        capture
            .events()
            .iter()
            .all(|event| event.field("event") != Some(EVENT_CLOSE_TIMED_OUT))
    );
}

/// A close that cannot start its thread shuts the pipelines down on the
/// caller's, unbounded, rather than exiting with the buffered spans undelivered.
#[test]
fn a_close_that_cannot_start_its_thread_shuts_down_on_the_callers() {
    let telemetry = installed(&[(OTEL_ENDPOINT_KNOB, REFUSING)]);
    let subscriber = tracing_subscriber::registry().with(telemetry.layer());
    tracing::subscriber::with_default(subscriber, || {
        tracing::info_span!(target: RUNNER_SCOPE_NAME, RUN).in_scope(|| {});
    });
    let lost = telemetry.exports().spans_lost().clone();

    let capture = trace::Capture::install();
    telemetry.close_on(Duration::from_millis(200), |_work| {
        Err(std::io::Error::other("no thread to spare"))
    });

    assert_eq!(
        lost.count(),
        1,
        "the buffered run span reached the exporter on this thread"
    );
    assert!(
        capture
            .events()
            .iter()
            .all(|event| event.field("event") != Some(EVENT_CLOSE_TIMED_OUT)),
        "nothing was waited on, so nothing timed out"
    );
}
