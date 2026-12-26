//! A fixed span budget: so many spans a second, for the whole runner.
//!
//! ```text
//!   span starts ─► SpanSampler::should_sample
//!                    │ no parent: a run's root ─► charge the second; always kept
//!                    │ a parent that was shed  ─► shed, counted (its trace has a hole above it)
//!                    │ a kept parent ─► the second < RUNNER_SPANS_PER_SECOND?
//!                    │                    yes ─► kept   no ─► shed, counted
//! ```
//!
//! # Why the root is always kept
//!
//! Each run is its own trace, joined to the daemon's `fleet.delivery` span by
//! its `agentsfleet.turn.id`; its `agentsfleet.run.id` tells a redelivered
//! event's runs apart. A trace whose root was shed is a pile of children an
//! operator cannot find, so the root is never refused. It is charged to its
//! second when that second has room, so the children it admits make room for
//! it; in a second already spent it is kept uncharged. What bounds roots is the
//! rate runs start at, not this budget, so a second's exports can pass the
//! budget by the roots started after it was spent.
//!
//! # Why a shed span's children are shed
//!
//! The SDK keeps a span it dropped as the active parent of what starts inside
//! it. Admitting those children would export spans pointing at a parent the
//! collector never received — an orphaned subtree that spends the budget and
//! joins nothing. So a child of a span that was not sampled is shed and counted
//! like any other.
//!
//! # Why an atomic and no lock
//!
//! The sampler runs on every span start on every worker. The window is one
//! packed word, so admitting a span never waits on another worker and never
//! allocates.

use std::sync::Arc;
use std::time::Instant;

use opentelemetry::trace::{Link, SpanKind, TraceContextExt as _, TraceId, TraceState};
use opentelemetry::{Context, KeyValue};
use opentelemetry_sdk::trace::{SamplingDecision, SamplingResult, ShouldSample};

use self::window::SecondWindow;

mod window;

#[cfg(test)]
pub(crate) mod tests;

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
// limit: TE04
pub const RUNNER_SPANS_PER_SECOND: u32 = 128;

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
/// (`M-DI-HIERARCHY`): the pipeline takes it as a `ShouldSample`.
#[derive(Debug, Clone)]
pub struct SpanSampler {
    budget: Arc<Budget>,
}

impl SpanSampler {
    /// A sampler keeping `per_second` spans a second by `clock`, calling
    /// `shed` for every span it refuses.
    #[must_use]
    pub fn new(
        per_second: u32,
        clock: impl Seconds + 'static,
        shed: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        Self {
            budget: Arc::new(Budget {
                per_second,
                window: SecondWindow::default(),
                clock: Box::new(clock),
                shed: Box::new(shed),
            }),
        }
    }
}

impl ShouldSample for SpanSampler {
    fn should_sample(
        &self,
        parent_context: Option<&Context>,
        _trace_id: TraceId,
        _name: &str,
        _span_kind: &SpanKind,
        _attributes: &[KeyValue],
        _links: &[Link],
    ) -> SamplingResult {
        let parent = parent_context.filter(|context| context.has_active_span());
        let admitted = match parent {
            None => {
                let _charged = self.budget.charge();
                true
            }
            Some(shed) if !shed.span().span_context().is_sampled() => self.budget.refuse(),
            Some(_kept) => self.budget.charge() || self.budget.refuse(),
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

/// What the sampler decides by.
struct Budget {
    per_second: u32,
    window: SecondWindow,
    clock: Box<dyn Seconds>,
    shed: Box<dyn Fn() + Send + Sync>,
}

impl core::fmt::Debug for Budget {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Budget")
            .field("per_second", &self.per_second)
            .finish_non_exhaustive()
    }
}

impl Budget {
    /// Counts one span in this second, when it has room.
    fn charge(&self) -> bool {
        self.window.take(self.clock.second(), self.per_second)
    }

    /// A span refused: counted as shed, and never admitted.
    fn refuse(&self) -> bool {
        (self.shed)();
        false
    }
}
