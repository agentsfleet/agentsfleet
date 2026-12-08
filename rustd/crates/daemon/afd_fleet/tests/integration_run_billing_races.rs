//! Two writers on one run's usage, racing.
//!
//! A run's line numbers come from the lines it has already logged, read under
//! the run's row lock, so every pass that could add a line waits on that lock
//! and no two take the same number. These run the passes concurrently on
//! separate connections and check the outcome holds in every interleaving the
//! scheduler picks.
//!
//! Named `integration_*`; `make test-integration` runs them.
#![cfg(feature = "test-util")]
#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use af_core::id::Uuid7;
use afd_fleet::run::Committed;

use crate::report_seed::held;

/// How many times each race runs, so one lucky interleaving cannot pass it.
const ROUNDS: usize = 5;

/// The usage lines `run` has logged, by line number.
/// The run's lines as `(kind, seq)`, model lines first.
async fn line_numbers(fixtures: &crate::support::Fixtures, run: &Uuid7) -> Vec<(String, i64)> {
    sqlx::query_as("SELECT kind, seq FROM billing.usage_events WHERE run_id = $1 ORDER BY kind, seq")
        .bind(run)
        .fetch_all(
            &mut *fixtures
                .database
                .acquire()
                .await
                .expect("a pooled connection"),
        )
        .await
        .expect("the lines read")
}

const MODEL: &str = af_wire::usage::LineKind::Model.as_str();
const RUNTIME: &str = af_wire::usage::LineKind::Runtime.as_str();

const REQUEST_INPUT_TOKENS: u32 = 1_000;

/// One provider request, numbered `seq`, as a runner reports it.
const fn request(held: &crate::report_seed::Held, seq: u32) -> af_wire::usage::RequestUsage {
    af_wire::usage::RequestUsage {
        seq,
        at: held.now,
        input_tokens: REQUEST_INPUT_TOKENS,
        cached_input_tokens: 0,
        cache_write_tokens: 0,
        cache_write_5m_tokens: 0,
        cache_write_1h_tokens: 0,
        output_tokens: 100,
    }
}

/// A runner re-sends its report, carrying the same request, while the first
/// is still in flight: exactly one wins the run and logs its lines, the
/// other is told the run is already settled, and the run holds the request
/// once and one runtime line, not two of either.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn two_reports_of_one_run_log_one_final_line() {
    for _round in 0..ROUNDS {
        let held = held().await;
        held.run_a_slice().await;
        let run = &held.issued.run_id;
        let requests = [request(&held, 0)];
        let report = || {
            held.fixtures
                .commit_alone(&held.runs, run, &held.runner, &requests, held.now)
        };
        let (first, second) = tokio::join!(report(), report());

        let assigned = [&first, &second]
            .into_iter()
            .filter(|settled| matches!(settled, Committed::Settled { .. }))
            .count();
        assert_eq!(assigned, 1, "one report wins: {first:?} / {second:?}");
        assert!(
            [&first, &second]
                .iter()
                .any(|settled| matches!(settled, Committed::AlreadySettled)),
            "the other is told this runner already settled it"
        );
        let lines = line_numbers(&held.fixtures, run).await;
        let kinds: Vec<&str> = lines.iter().map(|(kind, _seq)| kind.as_str()).collect();
        assert_eq!(
            kinds,
            [MODEL, RUNTIME],
            "one request and one slice: {lines:?}"
        );
        assert_eq!(lines.first().map(|line| line.1), Some(0), "{lines:?}");

        held.fixtures.cleanup().await;
    }
}

/// A mid-run usage report and the final report race on one run, both carrying
/// the same model request: the request is stored once and the final report
/// bills the single runtime line.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_usage_report_racing_the_report_records_each_line_once() {
    for _round in 0..ROUNDS {
        let held = held().await;
        held.run_a_slice().await;
        let run = &held.issued.run_id;
        let requests = [request(&held, 0)];
        let plane = held.fixtures.plane();
        let usage = plane.record_usage_report(
            &held.runner,
            run,
            held.fence.as_u64(),
            &requests,
            held.now,
        );
        let report = held
            .fixtures
            .commit_alone(&held.runs, run, &held.runner, &requests, held.now);
        let (_usage_result, settled) = tokio::join!(usage, report);

        assert!(
            matches!(settled, Committed::Settled { .. }),
            "the report wins its own run whatever order: {settled:?}"
        );
        let lines = line_numbers(&held.fixtures, run).await;
        let seqs_of = |wanted: &str| -> Vec<i64> {
            lines
                .iter()
                .filter(|(kind, _seq)| kind == wanted)
                .map(|line| line.1)
                .collect()
        };
        assert_eq!(
            seqs_of(MODEL),
            [0],
            "the shared request is stored once: {lines:?}"
        );
        let runtime = seqs_of(RUNTIME);
        assert_eq!(
            runtime.len(),
            1,
            "final settlement bills exactly one runtime slice: {lines:?}"
        );

        drop(plane);
        held.fixtures.cleanup().await;
    }
}
