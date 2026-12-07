//! The runner's layer exports its own spans and nothing else.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::time::{Duration, Instant};

use std::sync::atomic::Ordering;

use af_core::env::MapEnv;
use af_core::test_util::trace;
use af_observability::semconv::RUNNER_SCOPE_NAME;
use af_otlp::{OTEL_ENDPOINT_KNOB, OTEL_TIMEOUT_KNOB};
use tracing_subscriber::layer::SubscriberExt as _;

use super::{EVENT_CLOSE_TIMED_OUT, EVENT_DISABLED, EVENT_STARTED, Telemetry, announce_disabled};
use crate::budget::tests::Hand;
use crate::budget::{Limits, MAX_RUN_SPANS, RUNNER_SPANS_PER_SECOND};
use crate::endpoint::Endpoint;

/// The runner's root span, as the supervisor names it.
const RUN: &str = "runner.run";

/// A runner child span.
const TOOL: &str = "execute_tool";

/// A pipeline exporting to `endpoint`.
fn installed(pairs: &[(&'static str, &str)]) -> Telemetry {
    let endpoint = Endpoint::from_env(&MapEnv::from_pairs(pairs.iter().copied()))
        .expect("every knob reads")
        .expect("an endpoint is configured");
    Telemetry::install(&endpoint).expect("the pipeline builds")
}

/// A collector that refuses every connection, promptly: what it loses, the
/// exporter counts, so the count is exactly what reached the exporter.
const REFUSING: &str = "http://127.0.0.1:1";

/// Only the runner's spans reach the exporter: a library's span and a log
/// record inside a runner span are never sent.
///
/// Read through the loss count against a collector that refuses everything,
/// so no server is needed and the number is exactly what was handed over.
#[test]
fn the_layer_exports_the_runners_spans_and_nothing_else() {
    let endpoint = Endpoint::from_env(&MapEnv::from_pairs([(OTEL_ENDPOINT_KNOB, REFUSING)]))
        .expect("every knob reads")
        .expect("an endpoint is configured");
    let telemetry = Telemetry::install(&endpoint).expect("the pipeline builds");
    let subscriber = tracing_subscriber::registry().with(telemetry.layer());

    tracing::subscriber::with_default(subscriber, || {
        let run = tracing::info_span!(target: RUNNER_SCOPE_NAME, "runner.run");
        let _entered = run.enter();
        tracing::info!(target: RUNNER_SCOPE_NAME, event = "a_log_line", "not a span");
        tracing::info_span!(target: RUNNER_SCOPE_NAME, "execute_tool").in_scope(|| {});
        tracing::info_span!(target: "rig::completions", "a_library_span").in_scope(|| {});
    });
    telemetry.flush();

    assert_eq!(
        telemetry.exports().spans_lost().count(),
        2,
        "the run and its call reached the exporter; the library span and the \
         log record did not"
    );
}

/// The started line names the knob and the protocol, never the endpoint; the
/// disabled line names the knob that would turn export on.
#[test]
fn the_export_lines_name_the_knob_and_never_the_endpoint() {
    let endpoint = Endpoint::from_env(&MapEnv::from_pairs([(OTEL_ENDPOINT_KNOB, REFUSING)]))
        .expect("every knob reads")
        .expect("an endpoint is configured");
    let telemetry = Telemetry::install(&endpoint).expect("the pipeline builds");

    let capture = trace::Capture::install();
    telemetry.announce();
    announce_disabled();

    let started = capture.only(EVENT_STARTED);
    assert_eq!(started.field("knob"), Some(OTEL_ENDPOINT_KNOB));
    assert_eq!(started.field("protocol"), Some("http/protobuf"));
    assert_eq!(
        capture.only(EVENT_DISABLED).field("knob"),
        Some(OTEL_ENDPOINT_KNOB)
    );
    let rendered = format!("{:?}", capture.events());
    assert!(
        !rendered.contains(REFUSING),
        "the endpoint's value never reaches a log: {rendered}"
    );
}

/// The production pipeline carries the span budget: a run far past it
/// hands the exporter no more than one run's worth.
///
/// Read through the loss count against a collector that refuses everything,
/// so the count is exactly what the sampler let through. One second admits
/// at least its own budget; no run, however many seconds it spans, passes
/// its per-run cap.
#[test]
fn the_pipeline_sheds_a_run_past_its_budget() {
    let endpoint = Endpoint::from_env(&MapEnv::from_pairs([(OTEL_ENDPOINT_KNOB, REFUSING)]))
        .expect("every knob reads")
        .expect("an endpoint is configured");
    let telemetry = Telemetry::install(&endpoint).expect("the pipeline builds");
    let subscriber = tracing_subscriber::registry().with(telemetry.layer());
    let calls = MAX_RUN_SPANS * 2;

    tracing::subscriber::with_default(subscriber, || {
        let run = tracing::info_span!(target: RUNNER_SCOPE_NAME, "runner.run");
        let _entered = run.enter();
        for _call in 0..calls {
            tracing::info_span!(target: RUNNER_SCOPE_NAME, "execute_tool").in_scope(|| {});
        }
    });
    telemetry.flush();

    let sent = telemetry.exports().spans_lost().count();
    // The root is inside the second's budget, so one second admits the root
    // and its budget's remainder.
    let floor = RUNNER_SPANS_PER_SECOND as usize;
    let cap = MAX_RUN_SPANS as usize;
    assert!(
        (floor..=cap).contains(&sent),
        "{sent} of {} spans reached the exporter; the budget admits {floor} to {cap}",
        calls + 1
    );
}

/// A chosen per-run cap reaches the pipeline's sampler: a run under a cap
/// below one second's budget exports no more than that cap.
#[test]
fn a_chosen_run_cap_sheds_a_run_past_it() {
    let endpoint = Endpoint::from_env(&MapEnv::from_pairs([(OTEL_ENDPOINT_KNOB, REFUSING)]))
        .expect("every knob reads")
        .expect("an endpoint is configured");
    let cap = 8;
    let limits = Limits {
        per_run: cap,
        ..Limits::default()
    };
    let telemetry = Telemetry::install_capped(&endpoint, limits).expect("the pipeline builds");
    let subscriber = tracing_subscriber::registry().with(telemetry.layer());

    tracing::subscriber::with_default(subscriber, || {
        let run = tracing::info_span!(target: RUNNER_SCOPE_NAME, "runner.run");
        let _entered = run.enter();
        for _call in 0..cap * 4 {
            tracing::info_span!(target: RUNNER_SCOPE_NAME, "execute_tool").in_scope(|| {});
        }
    });
    telemetry.flush();

    assert_eq!(telemetry.exports().spans_lost().count(), cap as usize);
}

/// A finished run gives its slot back through the production pipeline: a
/// runner that has run more runs than its table holds still exports a new
/// run's children.
///
/// The reaper reads the root's end through the pipeline's one processor, so a
/// bridge or pipeline change that stopped it seeing roots would leak a slot
/// per run, and once the table filled every later child would be shed.
/// Moving the hand clock on puts the run in a second its roots never charged,
/// so only a leaked slot could shed the last child.
#[test]
fn a_finished_run_frees_its_slot_through_the_production_pipeline() {
    let clock = Hand::default();
    let endpoint = Endpoint::from_env(&MapEnv::from_pairs([(OTEL_ENDPOINT_KNOB, REFUSING)]))
        .expect("every knob reads")
        .expect("an endpoint is configured");
    let telemetry = Telemetry::install_on(&endpoint, clock.clone(), Limits::default())
        .expect("the pipeline builds");
    let subscriber = tracing_subscriber::registry().with(telemetry.layer());
    let runs = usize::try_from(af_core::limits::MAX_WORKERS).unwrap_or(usize::MAX) * 4;

    tracing::subscriber::with_default(subscriber, || {
        for _run in 0..runs {
            tracing::info_span!(target: RUNNER_SCOPE_NAME, RUN).in_scope(|| {});
        }
        clock.0.fetch_add(1, Ordering::SeqCst);
        tracing::info_span!(target: RUNNER_SCOPE_NAME, RUN).in_scope(|| {
            tracing::info_span!(target: RUNNER_SCOPE_NAME, TOOL).in_scope(|| {});
        });
    });
    telemetry.flush();

    assert_eq!(
        telemetry.exports().spans_lost().count(),
        runs + 2,
        "every root, and the last run's child: the earlier runs gave their slots back"
    );
}

/// Every span the production budget sheds is counted: what reached the
/// exporter and what was counted suppressed add up to every span started.
#[cfg(feature = "test-util")]
#[tokio::test]
async fn every_span_the_budget_sheds_is_counted() {
    use crate::testing::{Recorded, Tally, scoped};

    let telemetry = installed(&[(OTEL_ENDPOINT_KNOB, REFUSING)]);
    let subscriber = tracing_subscriber::registry().with(telemetry.layer());
    let calls = MAX_RUN_SPANS * 2;
    let (tally, recorded) = Tally::new();

    scoped(tally, async {
        tracing::subscriber::with_default(subscriber, || {
            let run = tracing::info_span!(target: RUNNER_SCOPE_NAME, RUN);
            let _entered = run.enter();
            for _call in 0..calls {
                tracing::info_span!(target: RUNNER_SCOPE_NAME, TOOL).in_scope(|| {});
            }
        });
    })
    .await;
    let telemetry = tokio::task::spawn_blocking(move || {
        telemetry.flush();
        telemetry
    })
    .await
    .expect("the flush runs");

    let sent = u64::try_from(telemetry.exports().spans_lost().count()).unwrap_or(u64::MAX);
    let shed: u64 = recorded
        .try_iter()
        .filter_map(|recorded| match recorded {
            Recorded::SpansSuppressed(spans) => Some(spans),
            _other => None,
        })
        .sum();
    assert_eq!(
        sent + shed,
        u64::from(calls) + 1,
        "every span is either exported or counted as suppressed"
    );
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

/// The process records into one pipeline's families: a second install in
/// the same process says it is not the recorder.
#[test]
fn a_second_install_is_not_the_recorder() {
    let _first = installed(&[(OTEL_ENDPOINT_KNOB, REFUSING)]);
    let second = installed(&[(OTEL_ENDPOINT_KNOB, REFUSING)]);

    assert!(
        !second.recording(),
        "the first install in this process kept the recorder"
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
