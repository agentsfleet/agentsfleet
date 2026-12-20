//! The unit half: what the counter counts, and what resets it.
//!
//! The property that a failing exporter never BLOCKS a recording call needs a
//! real provider and a real reader, so it is proven in `tests/otlp_outage.rs`
//! beside the span-side claim it twins. What is proven here is the arithmetic
//! that test reads: cycles counted once, a run that grows while the collector
//! is down and ends when it answers, and temporality passed through rather
//! than answered for.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use opentelemetry_sdk::error::{OTelSdkError, OTelSdkResult};
use opentelemetry_sdk::metrics::Temporality;
use opentelemetry_sdk::metrics::data::ResourceMetrics;
use opentelemetry_sdk::metrics::exporter::PushMetricExporter;

use super::{BatchDrops, CountingMetricExporter};

/// An exporter whose answer a test chooses, so the wrapper's arithmetic is
/// observed rather than inferred from a real collector's timing.
#[derive(Debug)]
struct Scripted {
    /// Whether the next export fails.
    failing: Arc<std::sync::atomic::AtomicBool>,
    /// Attempts made, proving the wrapper delegates rather than short-circuits.
    attempts: Arc<AtomicUsize>,
    /// What this exporter claims, so pass-through can be asserted.
    temporality: Temporality,
    /// Flushes and shutdowns that reached this exporter, proving the wrapper
    /// forwarded rather than answering for itself.
    flushes: Arc<AtomicUsize>,
    shutdowns: Arc<AtomicUsize>,
}

impl Scripted {
    fn new(temporality: Temporality) -> Self {
        Self {
            failing: Arc::new(std::sync::atomic::AtomicBool::new(false)),
            attempts: Arc::new(AtomicUsize::new(0)),
            temporality,
            flushes: Arc::new(AtomicUsize::new(0)),
            shutdowns: Arc::new(AtomicUsize::new(0)),
        }
    }
}

impl PushMetricExporter for Scripted {
    // Ready rather than `async`: nothing here awaits, and the trait returns an
    // `impl Future` so an exporter that already has its answer hands one back.
    fn export(&self, _metrics: &ResourceMetrics) -> impl Future<Output = OTelSdkResult> + Send {
        self.attempts.fetch_add(1, Ordering::SeqCst);
        let answer = if self.failing.load(Ordering::SeqCst) {
            Err(OTelSdkError::InternalFailure(
                "the collector is not answering".to_owned(),
            ))
        } else {
            Ok(())
        };
        std::future::ready(answer)
    }

    fn force_flush(&self) -> OTelSdkResult {
        self.flushes.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn shutdown_with_timeout(&self, _timeout: Duration) -> OTelSdkResult {
        self.shutdowns.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    fn temporality(&self) -> Temporality {
        self.temporality
    }
}

/// Total and consecutive loss counts track outages, reset the run on delivery,
/// restart cleanly on a later outage, and stay shared across clones.
#[test]
fn test_batch_drops_tracks_outage_recovery_and_shared_clones() {
    let drops = BatchDrops::new();
    let reported = drops.clone();

    assert_eq!((drops.failed(), drops.consecutive()), (0, 0));
    assert_eq!((reported.failed(), reported.consecutive()), (0, 0));

    assert_eq!(drops.lost(), 1, "the first loss is a run of one");
    assert_eq!((drops.failed(), drops.consecutive()), (1, 1));
    assert_eq!((reported.failed(), reported.consecutive()), (1, 1));

    for expected in 2..=5 {
        assert_eq!(drops.lost(), expected);
    }
    assert_eq!((drops.failed(), drops.consecutive()), (5, 5));
    assert_eq!((reported.failed(), reported.consecutive()), (5, 5));

    drops.delivered();
    assert_eq!(
        (drops.failed(), drops.consecutive()),
        (5, 0),
        "a delivered cycle ends the run but keeps the total"
    );
    assert_eq!((reported.failed(), reported.consecutive()), (5, 0));

    assert_eq!(
        drops.lost(),
        1,
        "a new outage after recovery starts a fresh run of one"
    );
    assert_eq!((drops.failed(), drops.consecutive()), (6, 1));
    assert_eq!((reported.failed(), reported.consecutive()), (6, 1));
}

/// The wrapper answers the INNER exporter's temporality.
///
/// Load-bearing rather than cosmetic: the SDK asks the exporter which
/// temporality it wants and aggregates to match, so a wrapper answering for
/// itself would rewrite every family flowing through it — turning the cost
/// families' delta windows into running totals with nothing to notice.
#[test]
fn test_temporality_is_the_inner_exporters() {
    for declared in [Temporality::Delta, Temporality::Cumulative] {
        let wrapped = CountingMetricExporter::new(Scripted::new(declared));
        assert_eq!(wrapped.temporality(), declared);
    }
}

/// A wrapped exporter starts clean, so the first reading a test takes is the
/// first thing that happened.
#[test]
fn test_a_wrapped_exporter_starts_clean() {
    let wrapped = CountingMetricExporter::new(Scripted::new(Temporality::Delta));
    assert_eq!(wrapped.drops().failed(), 0);
    assert_eq!(wrapped.drops().consecutive(), 0);
    assert!(format!("{wrapped:?}").contains("CountingMetricExporter"));
}

/// Flush and shutdown reach the real exporter rather than stopping at the
/// wrapper.
///
/// The twin of the span wrapper's transparency test, and it matters for the
/// same reason: a wrapper answering `Ok(())` on its own behalf would look
/// correct everywhere — nothing errors, no counter moves — while whatever the
/// real exporter still held is discarded at shutdown without a word. This
/// wrapper sits on the path of every metric this process exports, so its
/// transparency is worth an assertion rather than a reading of the source.
#[test]
fn test_flush_and_shutdown_are_delegated_not_answered() {
    let collector = Scripted::new(Temporality::Delta);
    let flushes = Arc::clone(&collector.flushes);
    let shutdowns = Arc::clone(&collector.shutdowns);
    let wrapped = CountingMetricExporter::new(collector);

    wrapped
        .force_flush()
        .expect("a live collector accepts a flush");
    wrapped
        .shutdown_with_timeout(Duration::from_secs(1))
        .expect("a live collector accepts a shutdown");

    assert_eq!(
        flushes.load(Ordering::SeqCst),
        1,
        "the flush must reach the exporter underneath"
    );
    assert_eq!(
        shutdowns.load(Ordering::SeqCst),
        1,
        "the shutdown must reach the exporter underneath, or whatever it still \
         held is lost silently"
    );
}
