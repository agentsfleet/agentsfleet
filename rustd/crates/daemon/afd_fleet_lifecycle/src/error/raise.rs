//! How a failure becomes an [`Error`]: the lifts, and the raisers that bind data.
//!
//! Split from the type itself so [`super`] holds the vocabulary — the kinds, and
//! the one table pairing each with its code and sentence — while this holds the
//! ways to produce one. A reader asking "what can go wrong here" and a reader
//! asking "where does this get raised" are looking for different things.

use super::{Error, ErrorKind};

af_core::error_lifts!(Error, ErrorKind:
    afd_db::Error => Datastore,
    afd_credential::Error => Credential,
    af_fleet_runtime::Error => Name,
    af_crypto::error::Error => Entropy,
    af_core::error::Error => Identifier,
    garde::Report => Validation,
    afd_turns::Error => TurnWrite,
    afd_approval::Error => Approval,
    afd_ingress::Error => Triggers,
);

/// Reports a statement that failed, naming what it was doing.
pub(crate) fn query(context: &'static str) -> impl Fn(sqlx::Error) -> Error {
    move |source| ErrorKind::Query { context, source }.into()
}

/// Reports a column whose stored value is not one this build knows.
///
/// No `source`, and that is correct rather than lazy: nothing CAUSED the bytes
/// to be unknown — a newer daemon wrote a value this build has no variant for.
pub(crate) fn row_malformed(column: &'static str, stored: &str) -> Error {
    ErrorKind::RowMalformed {
        column,
        stored: stored.into(),
    }
    .into()
}

/// Refuses a request whose shape garde cannot express, with its sentence.
pub(crate) fn invalid(detail: &'static str) -> Error {
    ErrorKind::Invalid { detail }.into()
}

/// A stored row may hold private text, and serde quotes the value it refused,
/// so the cause keeps only its position and expected type.
pub(crate) fn stored(source: serde_json::Error) -> Error {
    ErrorKind::Stored {
        source: af_core::json::Unreadable::from(source),
    }
    .into()
}

/// A column every write of this crate fills read back empty: a stored fault,
/// reported as unreadable stored data rather than a missing resource.
pub(crate) fn absent(column: &'static str) -> Error {
    stored(<serde_json::Error as serde::de::Error>::missing_field(
        column,
    ))
}

#[cfg(test)]
#[path = "raise_tests.rs"]
mod tests;
