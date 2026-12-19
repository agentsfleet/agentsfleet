//! Contention, capacity, and diagnostic tests for the span budget.

use std::sync::Barrier;

use opentelemetry::Context;
use opentelemetry::trace::{TraceContextExt as _, TraceId};

use super::tests::Pipeline;
use super::{Limits, RUNNER_SPANS_PER_SECOND, TRACKED_RUNS, key};

/// Workers released together onto one run, as a burst of tool calls lands.
const WORKERS: usize = 128;

/// Calls each worker makes.
const CALLS_PER_WORKER: u32 = 4;

/// Runs `CALLS_PER_WORKER` children on each of `WORKERS` threads, all released
/// off one barrier, under one run of `pipeline`; ends the run after.
fn contend(pipeline: &Pipeline) {
    let run = pipeline.run();
    let barrier = Barrier::new(WORKERS);
    std::thread::scope(|scope| {
        for _worker in 0..WORKERS {
            scope.spawn(|| {
                barrier.wait();
                pipeline.children(&run, CALLS_PER_WORKER);
            });
        }
    });
    run.span().end();
}

/// Every span started, the root included.
fn started() -> u64 {
    u64::try_from(WORKERS).unwrap_or(u64::MAX) * u64::from(CALLS_PER_WORKER) + 1
}

/// A run under real contention keeps exactly its budget and counts every
/// other span: no reservation lost to a race, none counted twice.
#[test]
fn contended_children_never_overrun_a_run() {
    for _run in 0..5 {
        let pipeline = Pipeline::new(Limits {
            per_run: 64,
            per_second: u32::MAX,
        });

        contend(&pipeline);

        assert_eq!(pipeline.kept(), 64, "exactly the run's budget left");
        assert_eq!(
            u64::try_from(pipeline.kept()).unwrap_or(u64::MAX) + pipeline.shed(),
            started(),
            "every span is either kept or counted"
        );
        assert_eq!(pipeline.held(), 0);
    }
}

/// The per-second window under the same contention admits exactly its
/// budget, and a shed child hands its run reservation back.
#[test]
fn contended_children_never_overrun_the_second() {
    for _run in 0..5 {
        let pipeline = Pipeline::new(Limits {
            per_run: u32::MAX,
            per_second: 100,
        });

        contend(&pipeline);

        assert_eq!(
            pipeline.kept(),
            100,
            "the second's budget, the root's share included"
        );
        assert_eq!(
            u64::try_from(pipeline.kept()).unwrap_or(u64::MAX) + pipeline.shed(),
            started()
        );
    }
}

/// Every run a runner at its worker ceiling holds at once is tracked, so
/// none of their children is shed as untracked.
#[test]
fn every_run_a_full_runner_holds_is_tracked() {
    let pipeline = Pipeline::new(Limits::default());
    let workers = usize::try_from(af_core::limits::MAX_WORKERS).unwrap_or(usize::MAX);
    let runs: Vec<Context> = (0..workers).map(|_run| pipeline.run()).collect();

    for run in &runs {
        pipeline.children(run, 1);
    }

    assert_eq!(pipeline.shed(), 0, "a full runner's every run has a slot");
    assert!(TRACKED_RUNS >= workers);
    for run in runs {
        run.span().end();
    }
}

/// Two traces sharing their low half get different keys: the key folds both
/// halves, so two runs never share a slot by sharing half an id.
#[test]
fn traces_differing_only_in_their_high_half_get_different_keys() {
    let low = 5_u128;
    let first = TraceId::from((1_u128 << 64) | low);
    let second = TraceId::from((2_u128 << 64) | low);

    assert_ne!(key(first), key(second));
}

/// A runner at its per-second budget fills less of the pinned span queue than
/// the queue holds before the next send, so against a collector that keeps up
/// the queue never drops a span the budget admitted.
#[test]
fn the_per_second_budget_fits_the_pinned_queue() {
    let sends_every = usize::try_from(af_otlp::SPAN_SEND_EVERY.as_secs()).unwrap_or(usize::MAX);
    let per_second = usize::try_from(RUNNER_SPANS_PER_SECOND).unwrap_or(usize::MAX);

    assert!(
        per_second * sends_every <= af_otlp::SPAN_QUEUE,
        "{per_second} a second for {sends_every} s overruns a {}-span queue",
        af_otlp::SPAN_QUEUE
    );
}

/// A sampler logged at start-up names the limits it enforces and the runs it
/// tracks; its clock and its shed counter are callbacks with nothing to show.
#[test]
fn test_a_samplers_debug_names_its_limits_and_marks_what_it_leaves_out() {
    let pipeline = Pipeline::new(Limits {
        per_run: 7,
        per_second: 11,
    });

    let rendered = format!("{:?}", pipeline.sampler);

    assert!(rendered.contains("Budget"), "{rendered}");
    assert!(rendered.contains("per_run: 7"), "{rendered}");
    assert!(rendered.contains("per_second: 11"), "{rendered}");
    assert!(rendered.contains("runs"), "{rendered}");
    assert!(
        rendered.contains(".."),
        "the callbacks are marked as left out: {rendered}"
    );
}
