//! How a failure becomes an [`Error`]: the lifts, and the raisers that bind data.
//!
//! Split from the type itself so [`super`] holds the vocabulary — the kinds, and
//! the one table pairing each with its code and sentence — while this holds the
//! ways to produce one. A reader asking "what can go wrong here" and a reader
//! asking "where does this get raised" are looking for different things.

use super::{Error, ErrorKind};

af_core::error_lifts!(Error, ErrorKind:
    afd_db::Error => Datastore,
    af_crypto::error::Error => Crypto,
    af_core::error::Error => Mint,
);

/// Reports a statement that failed, naming what it was doing.
pub(crate) fn query(context: &'static str) -> impl Fn(sqlx::Error) -> Error {
    move |source| ErrorKind::Query { context, source }.into()
}

/// Refuses a delete over a credential that `model.tenant_models` still references
/// (`fk_tenant_models_secret`, SQLSTATE `23503`).
pub(crate) fn still_referenced() -> Error {
    ErrorKind::StillReferenced.into()
}
