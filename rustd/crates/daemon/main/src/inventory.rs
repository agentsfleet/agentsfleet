//! The long-lived tasks this process supervises.
//!
//! Runtime truth and nothing else. What [`crate::Supervisor::inventory`] must
//! equal once boot has finished, so a task added to boot without a name here —
//! or a name here that boot never spawns — is a failing test rather than a
//! comment nobody re-read.
//!
//! # What is deliberately NOT here
//!
//! The task ledger — which milestone owes the rows this build does not run yet
//! — is project metadata, and a daemon has no use for it: renumbering a
//! milestone would mean editing a shipped binary, and a row that landed would
//! leave a stale string compiled into every release.
//!
//! It lives in `docs/architecture/concurrency.md`. What the binary owes is
//! checked in `tests/daemon.rs`, which asserts by name that boot supervises
//! exactly the tasks named here.

/// The supervised name for the task that shuts the bus down on cancellation.
pub const BUS_SHUTDOWN: &str = "bus_shutdown";

/// The supervised name for the span exporter's flush loop.
pub const OTLP_EXPORT: &str = "otlp_export";

/// The task that delivers queued product events before the process exits.
///
/// Not the reporting itself — that is fire-and-forget on the client's own
/// background transport. This is its STOP: without it, events captured by the
/// last requests served are dropped when the client goes away.
pub const ANALYTICS_FLUSH: &str = "analytics_flush";

/// The task that delivers a fleet's answer back through the connector the
/// question arrived on.
///
/// It claims rows of `thread.deliveries`; see [`crate::outbound`].
pub const OUTBOUND_WORKER: &str = crate::outbound::OUTBOUND_WORKER;

/// The task that claims and dispatches due PostgreSQL timers across replicas;
/// see [`crate::timers`].
pub const TIMER_DISPATCHER: &str = crate::timers::TIMER_DISPATCHER;

/// The task that drains `billing.usage_settlement_queue` and reclaims expired
/// credit tranches and holds; see [`crate::billing`].
pub const BILLING_SETTLER: &str = crate::billing::BILLING_SETTLER;

/// The task that collects checkpoint generations and objects nothing names,
/// and deletes them from the bucket; see [`crate::checkpoint_maintenance`].
pub const CHECKPOINT_MAINTENANCE: &str = crate::checkpoint_maintenance::CHECKPOINT_MAINTENANCE;

/// Background task draining settled turns from `memory.ingest_jobs` into Postgres hybrid memory (`M269_001`).
pub const MEMORY_INGEST: &str = "memory:ingest";

/// Every long-lived task a fully booted daemon supervises, in spawn order.
///
/// The accept loop is not here: it is spawned by [`crate::serve::boot`] and is
/// the server rather than a background task, so it is asserted where it is
/// created instead of being listed as something boot must go and find.
pub const BACKGROUND_TASKS: &[&str] = &[
    BUS_SHUTDOWN,
    OUTBOUND_WORKER,
    TIMER_DISPATCHER,
    BILLING_SETTLER,
    CHECKPOINT_MAINTENANCE,
    MEMORY_INGEST,
    OTLP_EXPORT,
    ANALYTICS_FLUSH,
];
