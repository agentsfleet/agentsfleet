//! The span budget: so many a second, and what is shed past it.

use std::sync::atomic::{AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier};

use opentelemetry::Context;
use opentelemetry::trace::{Span as _, TraceContextExt as _, Tracer as _, TracerProvider as _};
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::trace::{SdkTracerProvider, SpanData, SpanExporter};

use super::window::SecondWindow;
use super::{RUNNER_SPANS_PER_SECOND, Seconds, SpanSampler};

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

/// A pipeline keeping so many spans a second, what it kept, what it shed, and
/// its clock.
struct Pipeline {
    provider: SdkTracerProvider,
    sampler: SpanSampler,
    kept: Arc<AtomicUsize>,
    shed: Arc<AtomicU64>,
    clock: Hand,
}

impl Pipeline {
    fn new(per_second: u32) -> Self {
        let clock = Hand::default();
        let shed = Arc::new(AtomicU64::new(0));
        let counted = Arc::clone(&shed);
        let sampler = SpanSampler::new(per_second, clock.clone(), move || {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        let kept = Kept::default();
        let provider = SdkTracerProvider::builder()
            .with_sampler(sampler.clone())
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
    fn run(&self) -> Context {
        let root = self.provider.tracer(SCOPE).start("runner.run");
        Context::current_with_span(root)
    }

    /// Starts and ends `count` children of `run`.
    fn children(&self, run: &Context, count: u32) {
        let tracer = self.provider.tracer(SCOPE);
        for _call in 0..count {
            tracer.start_with_context("execute_tool", run).end();
        }
    }

    fn kept(&self) -> usize {
        self.kept.load(Ordering::SeqCst)
    }

    fn shed(&self) -> u64 {
        self.shed.load(Ordering::SeqCst)
    }
}

// Value: protects=a long run keeps its whole trace; fails_when=a count over the
// whole run sheds what each second had room for; seam=the SDK's own pipeline
// under the sampler.
#[test]
fn a_long_run_keeps_every_span_its_seconds_had_room_for() {
    let pipeline = Pipeline::new(RUNNER_SPANS_PER_SECOND);
    let run = pipeline.run();

    for second in 0..10 {
        pipeline.clock.0.store(second, Ordering::SeqCst);
        pipeline.children(&run, 100);
    }
    run.span().end();

    assert_eq!(pipeline.kept(), 1_001, "a thousand calls and their run");
    assert_eq!(pipeline.shed(), 0);
}

/// A burst past the per-second budget is shed and counted, and the next
/// second admits again.
#[test]
fn test_span_budget_refills_each_second() {
    let pipeline = Pipeline::new(RUNNER_SPANS_PER_SECOND);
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
    let pipeline = Pipeline::new(1);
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
    let pipeline = Pipeline::new(2);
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

/// The per-second window under real contention admits exactly its budget and
/// counts every other span: none lost to a race, none counted twice.
///
/// Repeated, because a lost compare-and-swap shows up as an off-by-some only
/// when two workers collide.
#[test]
fn contended_children_never_overrun_the_second() {
    for _run in 0..5 {
        let pipeline = Pipeline::new(100);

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

/// A runner at its per-second budget fills less of the pinned span queue than
/// the queue holds before the next send, so against a collector that keeps up
/// the queue never drops a span the budget admitted. Roots started in a spent
/// second are outside this product; one per run, they are bounded by the
/// rate runs start at.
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

/// A sampler logged at start-up names the budget it enforces; its clock and its
/// shed counter are callbacks with nothing to show, and the rendering says so
/// rather than pretending it is whole.
#[test]
fn test_a_samplers_debug_names_its_budget_and_marks_what_it_leaves_out() {
    let pipeline = Pipeline::new(11);

    let rendered = format!("{:?}", pipeline.sampler);

    assert!(rendered.contains("per_second: 11"), "{rendered}");
    assert!(rendered.contains(".."), "{rendered}");
}
