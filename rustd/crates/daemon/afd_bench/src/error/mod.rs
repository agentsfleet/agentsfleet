//! The one error type this crate returns, and why every kind is a refusal.
//!
//! # A bench failure is a refusal to measure, never a bad measurement
//!
//! Everything here is raised BEFORE or INSTEAD OF a number. A cap exceeded, a
//! missing acknowledgement, a datastore that will not answer — each one ends
//! the run with no result file written. That is deliberate: a partial run read
//! as a measurement is worse than no run at all, because it is a number
//! somebody will quote. The one thing this type never describes is a slow
//! result; slowness is the output, not a failure.
//!
//! # The shared hull, like every crate whose error carries a cause
//!
//! Most kinds wrap the failure beneath them (`afd_db`, `sqlx`, the
//! filesystem) or carry the numbers that refused a run, which is the property
//! "The shared hull" in `docs/RUST_ERROR_STANDARD.md` uses to put a crate on the
//! hull. So [`Error`] is the `af_core::error_shell!` struct over a private
//! `ErrorKind`, and callers ask `is_*` questions instead of
//! matching variants.
//!
//! The codes come from the existing registry rather than a `BENCH_*` family:
//! nothing here reaches a tenant, and minting codes only a developer running a
//! make target can see would grow the list an operator reads. A refusal from
//! the environment answers the startup environment check; one from a datastore
//! answers that datastore's code; the rest answer the internal operation code.

mod accessors;
mod kind;
mod pre_flight;

pub(crate) use kind::ErrorKind;

/// The result every fallible function in this crate returns.
///
/// One alias per crate, defaulted to this crate's own [`Error`], so a reader
/// never has to check WHICH error a signature returns to know it is this one
/// (`docs/RUST_ERROR_STANDARD.md` rule 1).
pub type Result<T, E = Error> = core::result::Result<T, E>;

af_core::error_shell!(
    /// A refusal to run a measurement, with the backtrace of where it was raised.
    pub struct Error(ErrorKind);
);

af_core::error_lifts!(Error, ErrorKind:
    std::num::TryFromIntError => ConcurrencyUnrepresentable,
    afd_gateway::Error => StreamFaulted,
    tokio::sync::watch::error::RecvError => WakeClosed,
    reqwest::Error => ProviderTransportFaulted,
    afd_db::Error => DatabaseUnavailable,
    afd_bus::Error => BusUnavailable,
    afd_turns::view::Error => SteerPathFaulted,
    afd_fleet::Error => RunPathFaulted,
    afd_outbound::Error => OutboundPathFaulted,
    afd_fleet_lifecycle::Error => LiveSetFaulted,
    afd_turns::Error => LedgerUnreadable,
    afd_runner::Error => RunnerUnenrollable,
    sqlx::Error => FixtureUnseedable,
    af_observability::Error => InstrumentUnavailable,
    opentelemetry_sdk::error::OTelSdkError => InstrumentUnflushable,
    serde_json::Error => ResultUnrenderable,
    hdrhistogram::CreationError => LatencyUnavailable,
    hdrhistogram::errors::AdditionError => LatencyUnmergeable,
    hdrhistogram::RecordError => LatencyUnrecordable,
    af_crypto::error::Error => CredentialUnsealable,
    afd_vault::Error => CredentialUnstorable,
    af_core::error::Error => IdentifierRefused,
);

/// A shared seed's refusal, under its own kind: `afd_db`'s error lifts to
/// [`ErrorKind::DatabaseUnavailable`] by default, which a refused row is not.
/// A fleet create on the saturation shape's own write path, refused or
/// faulted: the lifecycle's error lifts as the live set's, so the path is
/// named here.
pub(crate) fn create_faulted(source: afd_fleet_lifecycle::Error) -> Error {
    ErrorKind::CreatePathFaulted { source }.into()
}

pub(crate) fn seed_refused(source: afd_db::Error) -> Error {
    ErrorKind::FixtureRefused { source }.into()
}
