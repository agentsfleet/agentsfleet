//! A fixed span budget: so many spans per run, so many per second.
//!
//! ```text
//!   span starts ─► RunSampler::should_sample
//!                    │ no parent: a run's root ─► claim a slot, charge the second; always kept
//!                    │ a parent that was shed    ─► shed, counted (its trace has a hole above it)
//!                    │ a kept parent: its run's slot ─► per-run count < MAX_RUN_SPANS?
//!                    │                                   per-second window < RUNNER_SPANS_PER_SECOND?
//!                    │                                   both ─► kept   either not ─► shed, counted
//!   root span ends ─► RunReaper::ended ─► the slot is free for the next run
//! ```
//!
//! # Why the root is always kept
//!
//! Each run is its own trace, joined to the daemon's `fleet.delivery` span by
//! its `agentsfleet.turn.id`; its `agentsfleet.run.id` tells a redelivered
//! event's runs apart. A trace
//! whose root was shed is a pile of children an operator cannot find, so the
//! root spends one of its run's spans and is never refused. It is charged to
//! its second when that second has room, so the children it admits make room
//! for it; in a second already spent it is kept uncharged. What bounds roots is
//! the rate runs start at, not this budget: one per run, and a runner holds
//! at most `MAX_WORKERS` runs at a time — so a second's exports can pass the
//! budget by the roots started after it was spent.
//!
//! # Why a shed span's children are shed
//!
//! The SDK keeps a span it dropped as the active parent of what starts inside
//! it. Admitting those children would export spans pointing at a parent the
//! collector never received — an orphaned subtree that spends its run's
//! budget and joins nothing. So a child of a span that was not sampled is shed
//! and counted like any other.
//!
//! # Why atomics and no lock
//!
//! The sampler runs on every span start on every worker. The run table is a
//! fixed array of slots claimed by compare-and-swap, and the window is one
//! packed word, so admitting a span never waits on another worker and never
//! allocates. A full table, which a leak would cause, sheds children rather
//! than growing.

use std::sync::Arc;
use std::time::Instant;

use af_core::limits::MAX_WORKERS;
use af_otlp::SpanEnd;
use opentelemetry::trace::{Link, SpanKind, TraceContextExt as _, TraceId, TraceState};
use opentelemetry::{Context, KeyValue};
use opentelemetry_sdk::trace::{SamplingDecision, SamplingResult, ShouldSample, SpanData};

use self::table::{RunTable, SecondWindow};

mod table;

#[cfg(test)]
mod contention_tests;
#[cfg(test)]
pub(crate) mod tests;

/// Spans one run may export, its root included: the root and 255 children.
///
/// Sized from the heaviest run the suites drive — the repair bundle's run,
/// a root, its `invoke_agent`, and a `chat` and an `execute_tool` per step,
/// under forty spans — with room for a run many times longer. A model looping
/// on one tool reaches it, and the rest of that run is counted, not sent.
pub const MAX_RUN_SPANS: u32 = 256;

/// Spans the whole runner may export per monotonic second: children, and the
/// roots that start while the second has room. A root in a spent second is
/// kept anyway, so this bounds everything but roots.
///
/// The batch processor holds [`af_otlp::SPAN_QUEUE`] spans and sends every
/// [`af_otlp::SPAN_SEND_EVERY`], both pinned, so 128 a second fills at most
/// 640 of its 2048: against a collector that keeps up, the queue never drops
/// a span the budget admitted. A collector slower than the budget is a
/// different matter — its failed exports are counted in
/// `agentsfleet_runner_otlp_entries_discarded_total`, and a queue it lets fill
/// drops inside the SDK, where nothing counts it.
pub const RUNNER_SPANS_PER_SECOND: u32 = 128;

/// Runs the table tracks at once: four times the most a runner can hold, so
/// a run's slot is free long before the table could fill.
const TRACKED_RUNS: usize = MAX_WORKERS as usize * 4;

/// The two budgets, adjustable for a test that needs one out of the way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Spans one run may export.
    pub per_run: u32,
    /// Spans the runner may export per second.
    pub per_second: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            per_run: MAX_RUN_SPANS,
            per_second: RUNNER_SPANS_PER_SECOND,
        }
    }
}

/// Which monotonic second it is.
pub trait Seconds: Send + Sync + core::fmt::Debug {
    /// Whole seconds since an origin of the clock's choosing.
    fn second(&self) -> u32;
}

/// The process's monotonic clock, counted from when the sampler was built.
#[derive(Debug, Clone, Copy)]
pub struct Monotonic(Instant);

impl Monotonic {
    /// A clock whose second zero is now.
    #[must_use]
    pub fn start() -> Self {
        Self(Instant::now())
    }
}

impl Seconds for Monotonic {
    fn second(&self) -> u32 {
        u32::try_from(self.0.elapsed().as_secs()).unwrap_or(u32::MAX)
    }
}

/// Decides, for every runner span, whether it is exported.
///
/// A concrete type implementing the SDK's own sampling trait
/// (`M-DI-HIERARCHY`): the pipeline takes it as a `ShouldSample`, and the
/// budget behind it is shared with its [`RunReaper`].
#[derive(Debug, Clone)]
pub struct RunSampler {
    budget: Arc<Budget>,
}

impl RunSampler {
    /// A sampler holding `limits`, reading `clock`, calling `shed` for every
    /// span it refuses.
    #[must_use]
    pub fn new(
        limits: Limits,
        clock: impl Seconds + 'static,
        shed: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            budget: Arc::new(Budget {
                limits,
                runs: RunTable::with_capacity(TRACKED_RUNS),
                window: SecondWindow::default(),
                clock: Box::new(clock),
                shed: Box::new(shed),
            }),
        }
    }

    /// The processor that frees a run's slot when its root span ends.
    #[must_use]
    pub fn reaper(&self) -> RunReaper {
        RunReaper {
            budget: Arc::clone(&self.budget),
        }
    }
}

impl ShouldSample for RunSampler {
    fn should_sample(
        &self,
        parent_context: Option<&Context>,
        trace_id: TraceId,
        _name: &str,
        _span_kind: &SpanKind,
        _attributes: &[KeyValue],
        _links: &[Link],
    ) -> SamplingResult {
        let parent = parent_context.filter(|context| context.has_active_span());
        let admitted = match parent {
            None => {
                self.budget.open(trace_id);
                true
            }
            Some(shed) if !shed.span().span_context().is_sampled() => self.budget.refuse(),
            Some(_kept) => self.budget.admit(trace_id),
        };
        SamplingResult {
            decision: if admitted {
                SamplingDecision::RecordAndSample
            } else {
                SamplingDecision::Drop
            },
            attributes: Vec::new(),
            trace_state: parent.map_or_else(TraceState::default, |context| {
                context.span().span_context().trace_state().clone()
            }),
        }
    }
}

/// Frees a run's slot in the budget when the run's root span ends.
///
/// An observer inside the pipeline's one processor rather than a processor of
/// its own, so the SDK moves each ended span once instead of cloning it for a
/// second processor (`af_otlp::SpanEnd` says why).
#[derive(Debug)]
pub struct RunReaper {
    budget: Arc<Budget>,
}

impl SpanEnd for RunReaper {
    fn ended(&self, span: &SpanData) {
        if span.parent_span_id == opentelemetry::trace::SpanId::INVALID {
            self.budget.close(span.span_context.trace_id());
        }
    }
}

/// The state the sampler and its reaper share.
struct Budget {
    limits: Limits,
    runs: RunTable,
    window: SecondWindow,
    clock: Box<dyn Seconds>,
    shed: Box<dyn Fn() + Send + Sync>,
}

impl core::fmt::Debug for Budget {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Budget")
            .field("limits", &self.limits)
            .field("runs", &self.runs)
            .finish_non_exhaustive()
    }
}

impl Budget {
    /// A run's root span started: its slot is claimed, its root counted
    /// against the run, and charged to the second when the second has room.
    /// A full table leaves the root kept and its children untracked, which
    /// sheds them; a spent second keeps the root uncharged, because a root is
    /// never refused.
    fn open(&self, trace: TraceId) {
        if !self.runs.open(key(trace)) {
            let error_code = af_core::error_code::INTERNAL_OPERATION_FAILED.as_str();
            let event = "telemetry_run_table_full";
            tracing::warn!(error_code, event);
        }
        let _charged = self
            .window
            .take(self.clock.second(), self.limits.per_second);
    }

    /// A child span started: kept when its run and the second both have
    /// room. A per-run reservation the second refused is handed back, so a
    /// run is charged only for what it exported.
    fn admit(&self, trace: TraceId) -> bool {
        let trace_key = key(trace);
        let admitted = match self.runs.find(trace_key) {
            Some(run) if run.reserve(self.limits.per_run) => {
                let fits = self
                    .window
                    .take(self.clock.second(), self.limits.per_second);
                if !fits {
                    run.unreserve(trace_key);
                }
                fits
            }
            // Untracked (the table was full when its root started) or spent.
            _refused => false,
        };
        if admitted { true } else { self.refuse() }
    }

    /// A span refused: counted as shed, and never admitted.
    fn refuse(&self) -> bool {
        (self.shed)();
        false
    }

    /// A run's root span ended: its slot is free.
    fn close(&self, trace: TraceId) {
        self.runs.close(key(trace));
    }
}

/// The table key a trace is tracked under: its two halves folded, avoiding sentinels.
fn key(trace: TraceId) -> u64 {
    let id = u128::from_be_bytes(trace.to_bytes());
    let folded = (id ^ (id >> 64)) & u128::from(u64::MAX);
    match u64::try_from(folded).unwrap_or(1) {
        0 | u64::MAX => 1,
        valid => valid,
    }
}
