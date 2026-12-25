//! What a fleet's recall costs, and what this process is holding.

use core::time::Duration;

use opentelemetry::KeyValue;
use opentelemetry::metrics::{Counter, Histogram};

use crate::error::Result;
use crate::metrics::declared::memory as declared;
use crate::metrics::instrument::{Instruments, Reading};
use crate::metrics::label::memory::{
    HttpStatusClass, MemoryBackendKind, MemoryOpOutcome, MemoryOperation, MemoryProviderCode,
};
use crate::metrics::observed::Observed;
use crate::producers::installed;
use crate::semconv;

/// Entries the last load window carried.
///
/// Published where the window is computed, because that is the only place the
/// number exists — a callback cannot re-derive it without redoing the
/// selection, under the pipeline lock, against rows it would have to fetch.
static WINDOW_ENTRIES: Observed = Observed::new();

/// Queued turns whose last save failed, as the ingest worker last counted them.
static UNSAVED: Observed = Observed::new();

/// When this process last saved a turn's memory, and when a save last failed,
/// each as Unix seconds. Whichever is later says how the newest try ended,
/// which a count of waiting turns cannot.
static LAST_SAVE: Observed = Observed::new();
static LAST_FAILED_SAVE: Observed = Observed::new();

/// Records that a try to save a turn's memory ended at `unix_seconds`, saved
/// or not.
pub fn save_tried(saved: bool, unix_seconds: u64) {
    if saved {
        LAST_SAVE.publish(unix_seconds);
    } else {
        LAST_FAILED_SAVE.publish(unix_seconds);
    }
}

/// Publishes how many settled turns still wait after a failed save, or
/// withdraws the reading when they could not be counted: a gap, never a zero.
pub fn unsaved_turns(waiting: Option<u64>) {
    match waiting {
        Some(turns) => UNSAVED.publish(turns),
        None => UNSAVED.withdraw(),
    }
}

/// Publishes what a load window carried, and what it left behind.
///
/// One call for the gauge and both counters, because a window that reported
/// its size without its drops would say a run was seeded and not that anything
/// was withheld from it.
pub fn load_window(kept: u64, dropped_entries: u64, dropped_bytes: u64) {
    WINDOW_ENTRIES.publish(kept);
    load_dropped(dropped_entries, dropped_bytes);
}

/// The instruments the memory paths record through.
#[derive(Debug)]
pub struct Handles {
    captured: Counter<u64>,
    push_failures: Counter<u64>,
    dropped_entries: Counter<u64>,
    dropped_bytes: Counter<u64>,
    skipped: Counter<u64>,
    search_zero_hits: Counter<u64>,
    degraded: Counter<u64>,
    search_ms: Histogram<f64>,
    ingest_ms: Histogram<f64>,
}

impl Handles {
    /// Claims every instrument this domain records through.
    ///
    /// # Errors
    ///
    /// Whatever [`Instruments`] refuses — see [`super::install`].
    pub(super) fn claim(instruments: &Instruments) -> Result<Self> {
        let handles = Self {
            captured: instruments.counter_u64(&declared::MEMORY_ENTRIES_CAPTURED_TOTAL)?,
            push_failures: instruments.counter_u64(&declared::MEMORY_PUSH_FAILURES_TOTAL)?,
            dropped_entries: instruments
                .counter_u64(&declared::MEMORY_LOAD_DROPPED_ENTRIES_TOTAL)?,
            dropped_bytes: instruments.counter_u64(&declared::MEMORY_LOAD_DROPPED_BYTES_TOTAL)?,
            skipped: instruments.counter_u64(&declared::MEMORY_CAPTURE_SKIPPED_TOTAL)?,
            search_zero_hits: instruments.counter_u64(&declared::MEMORY_SEARCH_ZERO_HITS_TOTAL)?,
            degraded: instruments.counter_u64(&declared::MEMORY_BACKEND_DEGRADED_TOTAL)?,
            search_ms: instruments.histogram_f64(&declared::MEMORY_SEARCH_MS)?,
            ingest_ms: instruments.histogram_f64(&declared::MEMORY_INGEST_MS)?,
        };

        // Each reads the value its producer last published, or reports a gap.
        for (family, last) in [
            (&declared::MEMORY_LOAD_WINDOW_ENTRIES, &WINDOW_ENTRIES),
            (&declared::MEMORY_UNSAVED_TURNS, &UNSAVED),
            (&declared::MEMORY_LAST_SAVE_SECONDS, &LAST_SAVE),
            (
                &declared::MEMORY_LAST_FAILED_SAVE_SECONDS,
                &LAST_FAILED_SAVE,
            ),
            (&declared::PROCESS_RESIDENT_MEMORY_BYTES, &RESIDENT),
        ] {
            instruments.gauge_u64(family, || {
                last.load().into_iter().map(Reading::unlabelled).collect()
            })?;
        }

        Ok(handles)
    }
}

/// This process's resident set, as its last sampler saw it.
///
/// Published rather than read in the callback: the reading comes from
/// `/proc/self/statm`, and a collection callback runs under the SDK's pipeline
/// lock where a syscall that stalls takes every family silent at once — which
/// is the hazard [`crate::metrics::observed`] exists to name.
static RESIDENT: Observed = Observed::new();

/// Publishes what a sampler just read, or withdraws the gauge when it could
/// not read at all.
///
/// `None` is a GAP rather than a zero: a process whose resident set could not
/// be read has not shrunk to nothing, and a zero there is a number an operator
/// would act on.
pub fn resident_observed(bytes: Option<u64>) {
    match bytes {
        Some(resident) => RESIDENT.publish(resident),
        None => RESIDENT.withdraw(),
    }
}

/// Records entries a fleet committed to memory.
pub fn captured(entries: u64) {
    if let Some(producers) = installed() {
        producers.memory.captured.add(entries, &[]);
    }
}

/// Records a capture the datastore would not take.
pub fn push_failed() {
    if let Some(producers) = installed() {
        producers.memory.push_failures.add(1, &[]);
    }
}

/// Records what a load window would not carry.
///
/// Both counters move together because the pair is the number worth reading: a
/// window that dropped one large entry and one that dropped forty small ones
/// are different problems, and either count alone hides which.
pub fn load_dropped(entries: u64, bytes: u64) {
    if let Some(producers) = installed() {
        producers.memory.dropped_entries.add(entries, &[]);
        producers.memory.dropped_bytes.add(bytes, &[]);
    }
}

/// Records captures this daemon declined to store at all.
pub fn capture_skipped(entries: u64) {
    if let Some(producers) = installed() {
        producers.memory.skipped.add(entries, &[]);
    }
}

/// Records a search that matched nothing.
///
/// Worth its own family because it is the signal that a fleet's memory is not
/// being reached: a search path can be perfectly healthy and useless.
pub fn search_found_nothing() {
    if let Some(producers) = installed() {
        producers.memory.search_zero_hits.add(1, &[]);
    }
}

/// Records an operation that fell back or failed on its backend, and why.
pub fn degraded(operation: MemoryOperation, status: HttpStatusClass, code: MemoryProviderCode) {
    if let Some(producers) = installed() {
        producers.memory.degraded.add(
            1,
            &[
                KeyValue::new(semconv::LABEL_OPERATION, operation.as_str()),
                KeyValue::new(semconv::LABEL_HTTP_STATUS_CLASS, status.as_str()),
                KeyValue::new(semconv::LABEL_PROVIDER_CODE, code.as_str()),
            ],
        );
    }
}

/// Records semantic memory backend search latency in milliseconds.
pub fn search_observed(backend: MemoryBackendKind, outcome: MemoryOpOutcome, elapsed: Duration) {
    if let Some(producers) = installed() {
        producers.memory.search_ms.record(
            elapsed.as_secs_f64() * 1_000.0,
            &[
                KeyValue::new(semconv::LABEL_BACKEND, backend.as_str()),
                KeyValue::new(semconv::LABEL_OUTCOME, outcome.as_str()),
            ],
        );
    }
}

/// Records async turn-settle memory extraction and reconciliation latency in milliseconds.
pub fn ingest_observed(backend: MemoryBackendKind, outcome: MemoryOpOutcome, elapsed: Duration) {
    if let Some(producers) = installed() {
        producers.memory.ingest_ms.record(
            elapsed.as_secs_f64() * 1_000.0,
            &[
                KeyValue::new(semconv::LABEL_BACKEND, backend.as_str()),
                KeyValue::new(semconv::LABEL_OUTCOME, outcome.as_str()),
            ],
        );
    }
}
