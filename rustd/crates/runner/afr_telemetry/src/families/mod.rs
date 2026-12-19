//! The runner's own metric families: declared in their own census, claimed
//! from it once, recorded through the [`Recorder`] they implement and the
//! provider [`Observer`] it extends.
//!
//! The census is `afr_telemetry/src/families/census.tsv`, compiled in and read by the
//! daemon's own registry reader, so the two binaries' censuses are one format
//! graded one way. Neither census declares the other's families.

use std::time::Duration;

use af_observability::metrics::instrument::Instruments;
use af_observability::metrics::label::http::{DiscardReason, Signal};
use af_observability::metrics::label::mcp::McpOutcome;
use af_observability::metrics::registry::Registry;
use af_observability::semconv::{LABEL_OUTCOME, LABEL_REASON, LABEL_SIGNAL};
use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Histogram};

use af_observability::metrics::label::models::CallOutcome;
use af_providers::observe::Observer;
use af_providers::observe::labels::{
    DecisionOutcome, DecisionProvider, DecisionPurpose, LABEL_PROVIDER, LABEL_PURPOSE, Provider,
    RetryReason,
};

use crate::labels::{
    BackgroundProcessExitKind, CacheTrimReason, CheckpointBundleTier, FrameDrop, LABEL_DAEMON,
    LABEL_EXIT_KIND, LABEL_TIER, LABEL_TOOL, PushFailure, SandboxBuild, SandboxPark,
    SandboxRelease, SandboxStart, SandboxWait, Tool, ToolOutcome, TurnOutcome,
};
use crate::record::Recorder;

mod declared;
#[cfg(test)]
mod harness;
#[cfg(test)]
mod tests;

pub use declared::*;

/// The runner's census, compiled in so a runner can never disagree with the
/// file its producers are graded against.
pub const CENSUS: &str = include_str!("census.tsv");

/// Reads the runner's census.
///
/// # Errors
/// A row the reader or the closed vocabularies reject.
pub fn registry() -> af_observability::Result<Registry> {
    Registry::read(CENSUS)
}

/// Every runner instrument, claimed once, recording into the export.
#[derive(Debug)]
pub struct Families {
    decisions: Counter<u64>,
    decision_duration: Histogram<f64>,
    turns: Histogram<f64>,
    memory_sources: Counter<u64>,
    model_calls: Histogram<f64>,
    model_tokens: Counter<u64>,
    model_cache_read: Counter<u64>,
    model_cache_write: Counter<u64>,
    model_first: Histogram<f64>,
    retries: Counter<u64>,
    sandbox_starts: Histogram<f64>,
    sandbox_waits: Histogram<f64>,
    sandbox_releases: Histogram<f64>,
    sandbox_builds: Counter<u64>,
    frames_dropped: Counter<u64>,
    push_failures: Counter<u64>,
    tool_calls: Histogram<f64>,
    out_of_memory: Counter<u64>,
    pids_limit_hits: Counter<u64>,
    sandbox_parks: Counter<u64>,
    spans_suppressed: Counter<u64>,
    entries_discarded: Counter<u64>,
    background_processes: Counter<u64>,
    checkpoint_bundles: Counter<u64>,
    checkpoint_bundle_files: Histogram<f64>,
    checkpoint_cache_trimmed: Counter<u64>,
    mcp_connect_ms: Histogram<f64>,
    mcp_call_ms: Histogram<f64>,
}

impl Families {
    /// Claims every runner family from `instruments`.
    ///
    /// # Errors
    /// A family the census does not declare, or declares as another kind or
    /// number: the code and the census were edited apart.
    pub fn claim(instruments: &Instruments) -> af_observability::Result<Self> {
        Ok(Self {
            decisions: instruments.counter_u64(&DECISION_EVALUATIONS)?,
            decision_duration: instruments.histogram_f64(&DECISION_DURATION)?,
            turns: instruments.histogram_f64(&PROVIDER_TURN_DURATION)?,
            memory_sources: instruments.counter_u64(&MEMORY_SOURCES)?,
            model_calls: instruments.histogram_f64(&MODEL_CALL_DURATION)?,
            model_tokens: instruments.counter_u64(&MODEL_TOKENS)?,
            model_cache_read: instruments.counter_u64(&MODEL_CACHE_READ)?,
            model_cache_write: instruments.counter_u64(&MODEL_CACHE_WRITE)?,
            model_first: instruments.histogram_f64(&MODEL_FIRST_TOKEN)?,
            retries: instruments.counter_u64(&PROVIDER_RETRIES)?,
            sandbox_starts: instruments.histogram_f64(&SANDBOX_START_DURATION)?,
            sandbox_waits: instruments.histogram_f64(&SANDBOX_WAIT_DURATION)?,
            sandbox_releases: instruments.histogram_f64(&SANDBOX_RELEASE_DURATION)?,
            sandbox_builds: instruments.counter_u64(&SANDBOX_BUILDS)?,
            frames_dropped: instruments.counter_u64(&ACTIVITY_FRAMES_DROPPED)?,
            push_failures: instruments.counter_u64(&MEMORY_PUSH_FAILURES)?,
            tool_calls: instruments.histogram_f64(&TOOL_CALL_DURATION)?,
            out_of_memory: instruments.counter_u64(&TOOL_OUT_OF_MEMORY)?,
            pids_limit_hits: instruments.counter_u64(&SANDBOX_PIDS_LIMIT_HITS)?,
            sandbox_parks: instruments.counter_u64(&SANDBOX_PARKS)?,
            spans_suppressed: instruments.counter_u64(&SPANS_SUPPRESSED)?,
            entries_discarded: instruments.counter_u64(&OTLP_ENTRIES_DISCARDED)?,
            background_processes: instruments.counter_u64(&BACKGROUND_PROCESSES)?,
            checkpoint_bundles: instruments.counter_u64(&CHECKPOINT_BUNDLES)?,
            checkpoint_bundle_files: instruments.histogram_f64(&CHECKPOINT_BUNDLE_FILES)?,
            checkpoint_cache_trimmed: instruments.counter_u64(&CHECKPOINT_CACHE_TRIMMED)?,
            mcp_connect_ms: instruments.histogram_f64(&MCP_CONNECT_MS)?,
            mcp_call_ms: instruments.histogram_f64(&MCP_CALL_MS)?,
        })
    }
}

impl Observer for Families {
    fn decision(
        &self,
        provider: DecisionProvider,
        purpose: DecisionPurpose,
        outcome: DecisionOutcome,
        elapsed: Duration,
    ) {
        let labels = [
            KeyValue::new(LABEL_PROVIDER, provider.as_str()),
            KeyValue::new(LABEL_PURPOSE, purpose.as_str()),
            KeyValue::new(LABEL_OUTCOME, outcome.as_str()),
        ];
        self.decisions.add(1, &labels);
        self.decision_duration
            .record(elapsed.as_secs_f64(), &labels);
    }

    fn model_tokens(&self, model: &str, provider: Provider, usage: af_wire::usage::ObservedTokens) {
        use af_observability::semconv::{ATTR_PROVIDER_NAME, ATTR_REQUEST_MODEL, ATTR_TOKEN_TYPE};
        let normalized = af_observability::semconv::provider::normalize(provider.as_str());
        for (kind, count) in [("input", usage.input), ("output", usage.output)] {
            if let Some(count) = count {
                let all = [
                    KeyValue::new(ATTR_REQUEST_MODEL, model.to_owned()),
                    KeyValue::new(ATTR_TOKEN_TYPE, kind),
                    KeyValue::new(ATTR_PROVIDER_NAME, normalized.unwrap_or_default()),
                ];
                let slice = if normalized.is_some() {
                    all.as_slice()
                } else {
                    all.get(..2).unwrap_or(&all)
                };
                self.model_tokens.add(count, slice);
            }
        }
        if usage.cache_read.is_some() || usage.cache_write.is_some() {
            let all = [
                KeyValue::new(ATTR_REQUEST_MODEL, model.to_owned()),
                KeyValue::new(ATTR_PROVIDER_NAME, normalized.unwrap_or_default()),
            ];
            let slice = if normalized.is_some() {
                all.as_slice()
            } else {
                all.get(..1).unwrap_or(&all)
            };
            if let Some(count) = usage.cache_read {
                self.model_cache_read.add(count, slice);
            }
            if let Some(count) = usage.cache_write {
                self.model_cache_write.add(count, slice);
            }
        }
    }

    fn model_call(
        &self,
        model: &str,
        provider: Provider,
        outcome: CallOutcome,
        elapsed: Duration,
        first_text: Option<Duration>,
    ) {
        use af_observability::semconv::{ATTR_PROVIDER_NAME, ATTR_REQUEST_MODEL};
        let normalized = af_observability::semconv::provider::normalize(provider.as_str());
        let all = [
            KeyValue::new(ATTR_REQUEST_MODEL, model.to_owned()),
            KeyValue::new(LABEL_OUTCOME, outcome.as_str()),
            KeyValue::new(ATTR_PROVIDER_NAME, normalized.unwrap_or_default()),
        ];
        let slice = if normalized.is_some() {
            all.as_slice()
        } else {
            all.get(..2).unwrap_or(&all)
        };
        self.model_calls.record(elapsed.as_secs_f64(), slice);
        if let Some(first) = first_text {
            self.model_first.record(first.as_secs_f64(), slice);
        }
    }

    fn retry(&self, provider: Provider, reason: RetryReason) {
        self.retries.add(
            1,
            &[
                KeyValue::new(LABEL_PROVIDER, provider.as_str()),
                KeyValue::new(LABEL_REASON, reason.as_str()),
            ],
        );
    }
}

impl Recorder for Families {
    fn memory_source(&self, source: crate::labels::MemorySource) {
        self.memory_sources.add(
            1,
            &[KeyValue::new(
                crate::labels::LABEL_MEMORY_SOURCE,
                source.as_str(),
            )],
        );
    }

    fn turn(&self, provider: Provider, outcome: TurnOutcome, elapsed: Duration) {
        self.turns.record(
            elapsed.as_secs_f64(),
            &[
                KeyValue::new(LABEL_PROVIDER, provider.as_str()),
                KeyValue::new(LABEL_OUTCOME, outcome.as_str()),
            ],
        );
    }

    fn sandbox_start(&self, outcome: SandboxStart, elapsed: Duration) {
        self.sandbox_starts.record(
            elapsed.as_secs_f64(),
            &[KeyValue::new(LABEL_OUTCOME, outcome.as_str())],
        );
    }

    fn sandbox_wait(&self, outcome: SandboxWait, elapsed: Duration) {
        self.sandbox_waits.record(
            elapsed.as_secs_f64(),
            &[KeyValue::new(LABEL_OUTCOME, outcome.as_str())],
        );
    }

    fn sandbox_release(&self, outcome: SandboxRelease, elapsed: Duration) {
        self.sandbox_releases.record(
            elapsed.as_secs_f64(),
            &[KeyValue::new(LABEL_OUTCOME, outcome.as_str())],
        );
    }

    fn frames_dropped(&self, reason: FrameDrop, frames: u64) {
        self.frames_dropped
            .add(frames, &[KeyValue::new(LABEL_REASON, reason.as_str())]);
    }

    fn push_failed(&self, reason: PushFailure) {
        self.push_failures
            .add(1, &[KeyValue::new(LABEL_REASON, reason.as_str())]);
    }

    fn tool_call(&self, tool: Tool, outcome: ToolOutcome, elapsed: Duration) {
        self.tool_calls.record(
            elapsed.as_secs_f64(),
            &[
                KeyValue::new(LABEL_TOOL, tool.as_str()),
                KeyValue::new(LABEL_OUTCOME, outcome.as_str()),
            ],
        );
    }

    fn out_of_memory(&self) {
        self.out_of_memory.add(1, &[]);
    }

    fn pids_limit_hit(&self) {
        self.pids_limit_hits.add(1, &[]);
    }

    fn sandbox_park(&self, outcome: SandboxPark) {
        self.sandbox_parks
            .add(1, &[KeyValue::new(LABEL_OUTCOME, outcome.as_str())]);
    }

    fn sandbox_build(&self, outcome: SandboxBuild) {
        self.sandbox_builds
            .add(1, &[KeyValue::new(LABEL_OUTCOME, outcome.as_str())]);
    }

    fn spans_suppressed(&self, spans: u64) {
        self.spans_suppressed.add(spans, &[]);
    }

    fn export_discarded(&self, signal: Signal, reason: DiscardReason, count: u64) {
        self.entries_discarded.add(
            count,
            &[
                KeyValue::new(LABEL_SIGNAL, signal.as_str()),
                KeyValue::new(LABEL_REASON, reason.as_str()),
            ],
        );
    }

    fn background_process(&self, daemon: bool, exit_kind: BackgroundProcessExitKind) {
        let daemon_label = if daemon { "true" } else { "false" };
        self.background_processes.add(
            1,
            &[
                KeyValue::new(LABEL_DAEMON, daemon_label),
                KeyValue::new(LABEL_EXIT_KIND, exit_kind.as_str()),
            ],
        );
    }

    fn checkpoint_bundle(&self, tier: CheckpointBundleTier, files: u32) {
        let labels = [KeyValue::new(LABEL_TIER, tier.as_str())];
        self.checkpoint_bundles.add(1, &labels);
        self.checkpoint_bundle_files
            .record(f64::from(files), &labels);
    }

    fn checkpoint_cache_trimmed(&self, reason: CacheTrimReason, entries: u64) {
        self.checkpoint_cache_trimmed
            .add(entries, &[KeyValue::new(LABEL_REASON, reason.as_str())]);
    }

    fn mcp_connect(&self, outcome: McpOutcome, elapsed: Duration) {
        self.mcp_connect_ms.record(
            elapsed.as_secs_f64() * 1_000.0,
            &[KeyValue::new(LABEL_OUTCOME, outcome.as_str())],
        );
    }

    fn mcp_call(&self, outcome: McpOutcome, elapsed: Duration) {
        self.mcp_call_ms.record(
            elapsed.as_secs_f64() * 1_000.0,
            &[KeyValue::new(LABEL_OUTCOME, outcome.as_str())],
        );
    }
}
