//! The subscriber every `tracing` emit in this process needs, and the slot the
//! exporter fills later.
//!
//! `tracing` is the emitting half and this daemon already uses it in 97 places.
//! `tracing_subscriber` is the receiving half: it filters by level, formats,
//! and writes. With none installed the macros are no-ops that do not even
//! evaluate their arguments, which is what a full boot producing one line of
//! output was.
//!
//! # Stderr is unconditional, and that is the whole failure posture
//!
//! Records go to stderr whether or not anything exports. It is the path that
//! works before the exporter is built, after it fails, and in every deployment
//! that configures no collector at all — so an operator debugging a dark
//! backend is reading the same stream they were reading before it went dark.
//!
//! # Why a slot rather than one subscriber built at boot
//!
//! The process-wide default can be set once. Command dispatch installs it
//! after resolving the file overlay. The fatal renderer reaches stderr even
//! when loading that file fails before subscriber installation. The exporter
//! those settings describe is built several hundred milliseconds later. A
//! reloadable layer is how the second half arrives without a second
//! `set_global_default` — and it is what lets a deployment with no collector
//! leave the slot empty forever, paying one `Option` per event.

use std::sync::OnceLock;

use af_core::env::EnvSource;
use tracing::level_filters::LevelFilter;
use tracing_subscriber::filter::Targets;
use tracing_subscriber::layer::SubscriberExt as _;
use tracing_subscriber::{Layer, Registry, reload};

use crate::tty::Rendering;
use af_otlp::Exports;

/// Where a record goes when nobody chose.
///
/// `info`, because the lines an incident needs — which routes mounted, which
/// gate refused, which run issued — are all `info`.
pub const DEFAULT_LEVEL: LevelFilter = LevelFilter::INFO;

/// What the slot holds once an exporter exists.
type Attached = Option<Box<dyn Layer<Registry> + Send + Sync>>;

/// The handle boot fills once it knows where telemetry goes.
///
/// Held by whoever installed the subscriber. A deployment that exports nothing
/// simply never calls [`Signals::attach`], and the slot stays empty for the
/// life of the process.
pub struct Signals(reload::Handle<Attached, Registry>);

impl core::fmt::Debug for Signals {
    /// A boxed layer carries nothing printable, and whether the slot is filled
    /// is the only fact about this a reader could act on — which the boot log
    /// already says.
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Signals").finish_non_exhaustive()
    }
}

impl Signals {
    /// Points this process's spans and log records at `exports`.
    ///
    /// Two bridges, because a span and an event are different signals and only
    /// one of them is a trace. Both read the SAME emits this daemon already
    /// writes — nothing is re-instrumented to export, which is what makes the
    /// stderr stream and the exported stream two views of one thing rather
    /// than two things that can disagree.
    ///
    /// Answers whether the slot took it. `false` means the subscriber it
    /// belongs to is gone, which cannot happen at boot and is not worth
    /// failing over if it somehow did.
    #[must_use]
    pub fn attach(&self, exports: &Exports) -> bool {
        let spans = tracing_opentelemetry::layer().with_tracer(
            opentelemetry::trace::TracerProvider::tracer(
                exports.tracer(),
                af_observability::semconv::SCOPE_NAME,
            ),
        );
        // An `Option` layer is a no-op when empty; this daemon always builds
        // its log pipeline, so the bridge is there whenever `exports` is.
        let records = exports
            .logger()
            .map(opentelemetry_appender_tracing::layer::OpenTelemetryTracingBridge::new);
        self.0
            .modify(|slot| *slot = Some(Box::new(spans.and_then(records))))
            .is_ok()
    }
}

/// The slot this process's subscriber holds, once one is installed.
///
/// A process global because the subscriber is one: `set_global_default` takes
/// the slot once, and threading the handle from `main` through the command
/// line into boot would be four signatures carrying a value that is already
/// unique by construction.
static SIGNALS: OnceLock<Signals> = OnceLock::new();

/// The slot an exporter attaches to, if a subscriber was installed.
#[must_use]
pub fn signals() -> Option<&'static Signals> {
    SIGNALS.get()
}

/// Installs the subscriber for the rest of the process, on stderr.
///
/// Stderr because stdout is already spoken for: the banner and every
/// subcommand's answer are a program interface, and interleaving records into
/// them would corrupt both. An unreadable level falls back rather than
/// refusing — a typo in a debugging aid must not stop a daemon booting.
///
/// Answers whether it took. `false` means something installed one first:
/// ordinary in a test binary, a bug at boot, and in neither case a reason to
/// refuse to serve. The slot it leaves behind is [`signals`].
pub fn install(env: &(impl EnvSource + ?Sized)) -> bool {
    let level = af_core::env::log_level(env, DEFAULT_LEVEL);
    let (slot, handle) = reload::Layer::new(Attached::None);
    // The slot is layered FIRST, so what it holds is a layer over the bare
    // registry: a reloadable layer's type names the subscriber beneath it, and
    // adding it last would name the whole stack instead.
    let subscriber = Registry::default().with(slot).with(log_filter(level)).with(
        tracing_subscriber::fmt::layer()
            .with_writer(std::io::stderr)
            .with_ansi(Rendering::of_stderr() == Rendering::Rich),
    );
    if tracing::subscriber::set_global_default(subscriber).is_err() {
        return false;
    }
    // `is_ok` rather than a bare set: a second call cannot happen after the
    // global default took, and answering the first caller's success is what
    // the boot path reads.
    SIGNALS.set(Signals(handle)).is_ok()
}

/// What the daemon logs at `level`: rig as `af_providers` holds it, and the MCP
/// library's errors alone. Below those it writes what an app sent, at any
/// length, and at `warn` an identifier with its line breaks intact.
fn log_filter(level: LevelFilter) -> Targets {
    af_providers::settings::log_filter(level).with_target("rmcp", level.min(LevelFilter::ERROR))
}

#[cfg(test)]
mod tests {
    use core::time::Duration;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use tracing::Level;
    use tracing::level_filters::LevelFilter;
    use tracing_subscriber::{Registry, reload};

    use tracing_subscriber::layer::SubscriberExt as _;

    use super::{Attached, Signals};
    use af_otlp::Encoding;

    use af_otlp::Exports;
    use af_otlp::{OTEL_ENDPOINT_KNOB, OtlpConfig};

    /// A collector nothing is listening on, as `telemetry/tests.rs` spells it.
    ///
    /// The bridges are BUILT here and never dialled, so an endpoint that
    /// resolved would make this depend on the network for nothing.
    const UNREACHABLE: &str = "http://127.0.0.1:1";

    fn exports() -> Result<Exports, Box<dyn std::error::Error>> {
        let config = OtlpConfig::new(UNREACHABLE, OTEL_ENDPOINT_KNOB)?
            .with_encoding(Encoding::HttpJson)
            .with_timeout(Duration::from_millis(50));
        let (exports, _instruments) = crate::telemetry::install(&config)?;
        Ok(exports)
    }

    /// The library repeats what an app sent below its errors, so none of that is
    /// logged, whatever level an operator asks for.
    #[test]
    fn the_mcp_library_logs_its_errors_alone() {
        let filter = super::log_filter(LevelFilter::TRACE);
        assert!(!filter.would_enable("rmcp::service", &Level::WARN));
        assert!(filter.would_enable("rmcp::service", &Level::ERROR));
        assert!(filter.would_enable("afd_api::mcp", &Level::TRACE));

        let off = super::log_filter(LevelFilter::OFF);
        assert!(!off.would_enable("rmcp::service", &Level::ERROR));
    }

    /// The reload slot takes the bridges, and `Debug` does not unfold it.
    ///
    /// Built from a handle of its own rather than through `install`. The
    /// process-wide slot is won by whoever installs a subscriber FIRST, so a
    /// test that reached `attach` through `logs::signals()` would reach it only
    /// when it happened to win that race — and would pass, silently exercising
    /// nothing, whenever it lost. `test_integration_telemetry.rs` is written that
    /// way and its early return is why this seam reads as uncovered.
    ///
    /// The `Debug` half is not decoration: a `{:?}` somebody adds later must
    /// not print a subscriber's innards into a log line.
    #[tokio::test]
    async fn the_reload_slot_takes_the_export_bridges() -> Result<(), Box<dyn std::error::Error>> {
        let (slot, handle) = reload::Layer::<Attached, Registry>::new(Attached::None);
        let signals = Signals(handle);

        let rendered = format!("{signals:?}");
        assert!(
            rendered.contains("Signals") && !rendered.contains("Handle"),
            "the rendering names the type without unfolding its handle: {rendered}"
        );

        assert!(
            signals.attach(&exports()?),
            "the live slot accepts the span and record bridges"
        );

        drop(slot);
        Ok(())
    }

    /// A record emitted before the slot is filled reaches no layer at all.
    ///
    /// This is the whole reason boot attaches the exporter before it opens
    /// anything that logs. It is not a preference about ordering: an empty
    /// slot does not buffer, delay, or replay — the record goes to stderr and
    /// is gone. `pool_initialized` and `pool_warmed` were emitted on the wrong
    /// side of this line for as long as `open_telemetry` ran after
    /// `open_runtime`, which is why a collector queried for "did this instance
    /// warm its pool?" returned nothing and settled nothing.
    ///
    /// Counts through the slot rather than asserting a call order, because an
    /// order is only evidence if the thing it protects is real. Reverse the
    /// two halves below and the first assertion fails.
    #[test]
    fn test_a_record_emitted_before_the_slot_is_filled_reaches_no_layer() {
        let seen = Arc::new(AtomicUsize::new(0));
        let (slot, handle) = reload::Layer::<Attached, Registry>::new(Attached::None);
        let subscriber = Registry::default().with(slot);
        let _guard = tracing::subscriber::set_default(subscriber);

        tracing::info!(event = "before_attach");
        assert_eq!(
            seen.load(Ordering::Relaxed),
            0,
            "nothing is attached yet, so nothing can have counted"
        );

        let counted = Arc::clone(&seen);
        let filled = handle
            .modify(|held| *held = Some(Box::new(Counting(counted))))
            .is_ok();
        assert!(filled, "the slot must take the layer");

        tracing::info!(event = "after_attach");
        assert_eq!(
            seen.load(Ordering::Relaxed),
            1,
            "the record emitted after the slot was filled is the one that reached it"
        );
    }

    /// A layer that does nothing but count what it was given.
    struct Counting(Arc<AtomicUsize>);

    impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Counting {
        fn on_event(
            &self,
            _event: &tracing::Event<'_>,
            _ctx: tracing_subscriber::layer::Context<'_, S>,
        ) {
            self.0.fetch_add(1, Ordering::Relaxed);
        }
    }
}
