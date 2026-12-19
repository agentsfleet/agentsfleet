//! The span budget: per run, per second, and the slot a run gives back.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use af_otlp::SpanEnd as _;
use opentelemetry::Context;
use opentelemetry::trace::{
    Span as _, TraceContextExt as _, TraceId, Tracer as _, TracerProvider as _,
};
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::trace::{SdkTracerProvider, Span, SpanData, SpanExporter, SpanProcessor};

use super::table::{RunTable, SecondWindow};
use super::{
    Limits, MAX_RUN_SPANS, RUNNER_SPANS_PER_SECOND, RunReaper, RunSampler, Seconds, TRACKED_RUNS,
    key,
};

/// The instrumentation scope this suite records under.
const SCOPE: &str = "a-test";

/// A clock a test moves by hand; the telemetry suite drives one too.
#[derive(Debug, Clone, Default)]
pub(crate) struct Hand(pub(crate) Arc<AtomicU32>);

impl Seconds for Hand {
    fn second(&self) -> u32 {
        self.0.load(Ordering::SeqCst)
    }
}

/// An exporter that counts what reached it.
#[derive(Debug, Clone, Default)]
struct Kept(Arc<AtomicUsize>);

impl SpanExporter for Kept {
    fn export(&self, batch: Vec<SpanData>) -> impl Future<Output = OTelSdkResult> + Send {
        self.0.fetch_add(batch.len(), Ordering::SeqCst);
        std::future::ready(Ok(()))
    }
}

/// The reaper as a processor of its own, as a bare SDK pipeline takes it; the
/// production pipeline runs it as an observer inside its one processor.
#[derive(Debug)]
struct Reaping(RunReaper);

impl SpanProcessor for Reaping {
    fn on_start(&self, _span: &mut Span, _cx: &Context) {}

    fn on_end(&self, span: SpanData) {
        self.0.ended(&span);
    }

    fn force_flush(&self) -> OTelSdkResult {
        Ok(())
    }

    fn shutdown_with_timeout(&self, _timeout: Duration) -> OTelSdkResult {
        Ok(())
    }
}

/// A pipeline under `limits`, what it kept, what it shed, and its clock.
pub(super) struct Pipeline {
    provider: SdkTracerProvider,
    pub(super) sampler: RunSampler,
    kept: Arc<AtomicUsize>,
    shed: Arc<AtomicU64>,
    clock: Hand,
}

impl Pipeline {
    pub(super) fn new(limits: Limits) -> Self {
        let clock = Hand::default();
        let shed = Arc::new(AtomicU64::new(0));
        let counted = Arc::clone(&shed);
        let sampler = RunSampler::new(limits, clock.clone(), move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let kept = Kept::default();
        let provider = SdkTracerProvider::builder()
            .with_sampler(sampler.clone())
            .with_span_processor(Reaping(sampler.reaper()))
            .with_simple_exporter(kept.clone())
            .build();
        Self {
            provider,
            sampler,
            kept: kept.0,
            shed,
            clock,
        }
    }

    /// Starts a run's root span, returning the context its children start in.
    pub(super) fn run(&self) -> Context {
        let root = self.provider.tracer(SCOPE).start("runner.run");
        Context::current_with_span(root)
    }

    /// Starts and ends `count` children of `run`.
    pub(super) fn children(&self, run: &Context, count: u32) {
        let tracer = self.provider.tracer(SCOPE);
        for _call in 0..count {
            tracer.start_with_context("execute_tool", run).end();
        }
    }

    pub(super) fn kept(&self) -> usize {
        self.kept.load(Ordering::SeqCst)
    }

    pub(super) fn shed(&self) -> u64 {
        self.shed.load(Ordering::SeqCst)
    }

    pub(super) fn held(&self) -> usize {
        self.sampler.budget.runs.held()
    }
}

/// A run past `MAX_RUN_SPANS` exports exactly that many, root included,
/// and counts the rest; its slot is free once its root ends.
#[test]
fn test_run_spans_stop_at_the_budget() {
    let pipeline = Pipeline::new(Limits {
        per_second: u32::MAX,
        ..Limits::default()
    });
    let run = pipeline.run();
    assert_eq!(pipeline.held(), 1, "the root claimed its run's slot");

    // The root is one span, so this is the budget plus ten.
    pipeline.children(&run, MAX_RUN_SPANS + 9);
    run.span().end();

    assert_eq!(
        pipeline.kept(),
        MAX_RUN_SPANS as usize,
        "exactly the budget leaves"
    );
    assert_eq!(pipeline.shed(), 10, "and every span past it is counted");
    assert_eq!(pipeline.held(), 0, "the ended root gave its slot back");
}

/// A burst past the per-second budget is shed and counted, and the next
/// second admits again; a shed child costs its run nothing.
#[test]
fn test_span_budget_refills_each_second() {
    let pipeline = Pipeline::new(Limits {
        per_run: u32::MAX,
        ..Limits::default()
    });
    let run = pipeline.run();

    // The root took one of the second's spans, so the burst is shed past
    // the budget less one.
    pipeline.children(&run, RUNNER_SPANS_PER_SECOND + 5);
    assert_eq!(pipeline.shed(), 6, "the burst past the second is shed");
    assert_eq!(
        pipeline.kept(),
        RUNNER_SPANS_PER_SECOND as usize - 1,
        "the second admitted its budget, the root's share aside; the root waits for its end"
    );

    pipeline.clock.0.store(1, Ordering::SeqCst);
    pipeline.children(&run, 1);
    assert_eq!(pipeline.shed(), 6, "the next second admits again");
    run.span().end();
    assert_eq!(pipeline.kept(), RUNNER_SPANS_PER_SECOND as usize + 1);
}

/// A root is charged to its second while the second has room, and never
/// refused: the first root spends a one-span second and sheds its child, and
/// the next root, in the spent second, is kept uncharged.
#[test]
fn a_root_is_charged_to_its_second_and_never_refused() {
    let pipeline = Pipeline::new(Limits {
        per_run: u32::MAX,
        per_second: 1,
    });
    let first = pipeline.run();
    let second = pipeline.run();

    pipeline.children(&first, 1);
    first.span().end();
    second.span().end();

    assert_eq!(
        pipeline.kept(),
        2,
        "both roots, though the second was spent"
    );
    assert_eq!(
        pipeline.shed(),
        1,
        "the first root spent the second its child wanted"
    );
}

/// A span started under a shed span is shed too, even once the second has
/// room again: exported, it would point at a parent the collector never got.
#[test]
fn a_shed_spans_children_are_shed_with_it() {
    let pipeline = Pipeline::new(Limits {
        per_run: u32::MAX,
        per_second: 2,
    });
    let tracer = pipeline.provider.tracer(SCOPE);
    let run = pipeline.run();
    let kept = run.with_span(tracer.start_with_context("invoke_agent", &run));
    let shed = run.with_span(tracer.start_with_context("invoke_agent", &run));
    assert_eq!(
        pipeline.shed(),
        1,
        "the second's budget was the root and one child"
    );

    pipeline.clock.0.store(1, Ordering::SeqCst);
    pipeline.children(&shed, 1);
    pipeline.children(&kept, 1);
    kept.span().end();
    run.span().end();

    assert_eq!(
        pipeline.shed(),
        2,
        "the shed span's child is shed with it, with the second's room to spare"
    );
    assert_eq!(
        pipeline.kept(),
        3,
        "the root, the kept child and its own child"
    );
}

/// Two runs are budgeted apart: one spending its whole budget leaves the
/// other's untouched.
#[test]
fn two_runs_are_budgeted_apart() {
    let pipeline = Pipeline::new(Limits {
        per_run: 3,
        per_second: u32::MAX,
    });
    let first = pipeline.run();
    let second = pipeline.run();

    pipeline.children(&first, 5);
    pipeline.children(&second, 2);

    assert_eq!(pipeline.shed(), 3, "only the first run went over");
    first.span().end();
    second.span().end();
    assert_eq!(pipeline.kept(), 3 + 3);
    assert_eq!(pipeline.held(), 0);
}

/// A full table keeps every root and sheds the untracked run's children,
/// so a leak bounds itself rather than growing.
#[test]
fn a_full_table_keeps_the_root_and_sheds_its_children() {
    let pipeline = Pipeline::new(Limits::default());
    let runs: Vec<Context> = (0..TRACKED_RUNS).map(|_run| pipeline.run()).collect();
    assert_eq!(pipeline.held(), TRACKED_RUNS);

    let untracked = pipeline.run();
    pipeline.children(&untracked, 2);
    untracked.span().end();

    assert_eq!(pipeline.shed(), 2, "the untracked run's children are shed");
    assert_eq!(pipeline.kept(), 1, "its root is kept all the same");
    for run in runs {
        run.span().end();
    }
    assert_eq!(pipeline.held(), 0);
    let flushed = pipeline.provider.shutdown();
    assert!(
        flushed.is_ok(),
        "the reaper flushes and shuts down cleanly: {flushed:?}"
    );
}

/// The window counts a lagging second against the newer one, and a zero
/// budget admits nothing.
#[test]
fn the_window_never_runs_backwards() {
    let window = SecondWindow::default();
    assert!(window.take(5, 1));
    assert!(
        !window.take(4, 1),
        "second 4 arrived late and counts against 5"
    );
    assert!(window.take(6, 1));
    assert!(!SecondWindow::default().take(0, 0));
}

/// A run table finds, frees and refills a slot by key.
#[test]
fn a_slot_is_found_freed_and_reused() {
    let table = RunTable::with_capacity(2);
    assert!(table.open(7));
    assert!(table.find(7).is_some());
    table.close(7);
    assert!(table.find(7).is_none());
    assert!(table.open(9) && table.open(11));
    assert!(!table.open(13), "both slots are held");
    let slot = table.find(9).expect("9 holds a slot");
    assert!(
        slot.reserve(2),
        "its root counted one; the limit admits a second"
    );
    assert!(!slot.reserve(2));
    slot.unreserve(9);
    assert!(slot.reserve(2));
}

/// A trace's key is never the vacant word, even for the invalid trace.
#[test]
fn a_key_is_never_vacant() {
    assert_eq!(key(TraceId::INVALID), 1);
    assert_ne!(key(TraceId::from(42_u128)), 0);
}
