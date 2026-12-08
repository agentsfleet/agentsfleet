//! How a foreign error becomes this crate's.
//!
//! Split from [`super`] because it answers one question the constructors beside
//! it do not: which failures `?` may lift with no conversion written at the
//! call site. That is a policy about the crate's boundary, and
//! `RUST_ERROR_STANDARD` rule 2 is what it implements — compose with `From` so
//! `?` lifts, and reach for `map_err` only to ADD context the call site alone
//! knows.
//!
//! Each source lands in its own kind. Most are planes that moved to their own
//! crate — billing, credentials, gates, memory, events, outbound —
//! while the run still speaks THIS crate's error, so their faults compose in
//! with the code and sentence their own plane decided.
//!
//! Two foreign types are wrapped in more than one place, and the asymmetry is
//! deliberate: `af_core::error::Error` lifts into `Mint` here, while
//! `RowMalformed` keeps `#[source]` and its own builder, because a column that
//! will not parse needs the table and column names a bare conversion cannot
//! supply — and two lifts for one type is two `From` impls for one pair.
//! `af_fleet_runtime::Error` lifts whole into `ConfigUnreadable`: a fleet whose
//! stored config will not parse must not run under a config this daemon
//! guessed at, and the parser's own error says which rule the document broke.

use super::{Error, ErrorKind};

af_core::error_lifts!(Error, ErrorKind:
    std::num::TryFromIntError => UsageCount,
    object_store::Error => DurableTaskStorage,
    aws_sigv4::http_request::SigningError => DurableTaskStorageSigning,
    aws_sigv4::sign::v4::signing_params::BuildError => DurableTaskStorageSigningParameters,
    http::Error => DurableTaskStorageRequest,
    reqwest::Error => DurableTaskRemote,
    garde::Report => DecisionRequest,
    tokio::time::error::Elapsed => DurableTaskReadTimeout,
    af_core::json::Unreadable => DurableTaskDocument,
    afd_turns::Error => TurnWrite,
    afd_cron::Error => Cron,
    afd_ingress::Error => Triggers,
    af_context::Error => Context,
    afd_db::Error => Datastore,
    afd_runner::Error => Runner,
    afd_gate::Error => Gate,
    afd_approval::Error => Approval,
    afd_credential::Error => Credential,
    afd_billing::Error => Billing,
    afd_memory::Error => Memory,
    afd_turns::view::Error => Events,
    afd_outbound::Error => Outbound,
    af_core::error::Error => Mint,
    af_fleet_runtime::Error => ConfigUnreadable,
    af_crypto::error::Error => Entropy,
    af_secrets::Error => Scrub,
);

/// A vault failure reaches this crate through the credential plane, which
/// decided what a caller is told about it, so one conversion serves every read
/// of the vault here.
impl From<afd_vault::Error> for Error {
    fn from(source: afd_vault::Error) -> Self {
        Self::from(afd_credential::Error::from(source))
    }
}
