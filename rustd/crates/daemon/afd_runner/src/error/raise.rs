//! How a failure becomes an [`Error`]: the lifts, and the raisers that bind data.
//!
//! Split from the type itself so [`super`] holds the vocabulary — the kinds and
//! the one table pairing each with its code and sentence — while this holds the
//! ways to produce one.

use super::{Error, ErrorKind};

// Every lift is a `From`, so `?` does the conversion at the call site and no
// `map_err` appears on a path that adds nothing (`RUST_ERROR_STANDARD` rule 2).
// `sqlx::Error` and `serde_json::Error` are deliberately absent: both carry
// WHICH statement or column, context only the call site knows, so they go
// through [`query`] and [`stored_json`] instead of a blanket lift.
af_core::error_lifts!(Error, ErrorKind:
    afd_db::Error => Datastore,
    afd_turns::Error => TurnWrite,
    af_crypto::error::Error => Entropy,
    af_core::error::Error => Identifier,
);

/// Reports a statement that would not run, naming what it was doing.
///
/// A statement the API login's lock or statement bound ended is told apart
/// here, at the one place every statement failure passes, because the cure is
/// to retry rather than to treat the runner's request as a defect.
pub(crate) fn query(context: &'static str) -> impl Fn(sqlx::Error) -> Error {
    move |source| {
        if afd_db::error::is_bound_reached(&source) {
            ErrorKind::TimedOut { context, source }.into()
        } else {
            ErrorKind::Query { context, source }.into()
        }
    }
}

/// Reports a stored value this build cannot read, naming table and column.
pub(crate) fn row_malformed(
    table: &'static str,
    column: &'static str,
) -> impl Fn(af_core::error::Error) -> Error {
    move |source| {
        ErrorKind::RowMalformed {
            table,
            column,
            source,
        }
        .into()
    }
}

/// Refuses a caller, naming why in their language.
pub(crate) fn rejected(detail: &'static str) -> Error {
    ErrorKind::Rejected { detail }.into()
}

/// Preserves the parser cause while identifying this operator input field.
pub(crate) fn decision_model_id(source: af_core::error::Error) -> Error {
    ErrorKind::DecisionModelId { source }.into()
}

/// Reports an operator request addressed to no runner row.
pub(crate) fn runner_not_found() -> Error {
    ErrorKind::RunnerNotFound.into()
}

/// Refuses a self-test ask that a revoked runner can never collect.
pub(crate) fn selftest_refused() -> Error {
    ErrorKind::SelftestRefused.into()
}

/// Reports a runner row whose administrative state is outside the wire enum.
pub(crate) fn admin_state_malformed() -> Error {
    ErrorKind::AdminStateMalformed.into()
}

/// Reports a runner row whose assigned tier or posture is outside the wire enum.
pub(crate) fn assignment_malformed(column: &'static str) -> Error {
    ErrorKind::AssignmentMalformed { column }.into()
}

/// Reports JSONB text that did not survive decoding into its wire value.
pub(crate) fn stored_json(
    table: &'static str,
    column: &'static str,
) -> impl Fn(serde_json::Error) -> Error {
    move |source| {
        ErrorKind::StoredJson {
            table,
            column,
            source,
        }
        .into()
    }
}

/// Reports an authenticated runner whose row has since disappeared.
pub(crate) fn runner_vanished() -> Error {
    ErrorKind::RunnerVanished.into()
}

/// Refuses deleting a runner that is still in service.
pub(crate) fn runner_not_revoked() -> Error {
    ErrorKind::RunnerNotRevoked.into()
}

/// Refuses deleting a runner that still holds a live or unbilled run.
pub(crate) fn runner_still_running() -> Error {
    ErrorKind::RunnerStillRunning.into()
}

/// Refuses a second registration of a host its owner already registered.
pub(crate) fn host_registered(runner_id: af_core::id::Uuid7) -> Error {
    ErrorKind::HostRegistered { runner_id }.into()
}

/// Refuses a platform caller minting a tenant runner's token.
pub(crate) fn tenant_managed() -> Error {
    ErrorKind::TenantManaged.into()
}

/// One [`Error`] of every kind, labelled, for a suite that grades the surface.
///
/// A sample built here rather than in the suite means adding a kind without a
/// sample is a change in THIS file, next to the kind.
///
/// # Panics
/// When the turns crate stops declaring the outage kind this lifts. That
/// is a change in that crate's contract rather than a runtime condition, and
/// stopping here names it at the sample rather than at whichever assertion
/// happens to read the wrong value first — the reasoning
/// `afd_turns::error::one_of_each_kind` states for its own preconditions.
#[cfg(feature = "test-util")]
#[must_use]
pub fn one_of_each_kind() -> Vec<(&'static str, Error)> {
    let mut samples = core_samples();
    samples.extend(io_and_source_samples());
    samples
}

#[cfg(feature = "test-util")]
#[expect(
    clippy::expect_used,
    reason = "a sample builder whose own preconditions fail should stop the suite"
)]
fn core_samples() -> Vec<(&'static str, Error)> {
    vec![
        ("query", query("enrol a runner")(sqlx::Error::RowNotFound)),
        (
            "timed out",
            query("lock a runner host")(afd_db::error::database_answer("55P03")),
        ),
        ("runner vanished", runner_vanished()),
        ("runner not found", runner_not_found()),
        ("runner not revoked", runner_not_revoked()),
        ("runner still held", runner_still_running()),
        (
            "host registered",
            host_registered(
                af_core::id::Uuid7::parse("0199a801-1000-7000-8000-000000000001")
                    .expect("valid fixture"),
            ),
        ),
        ("tenant managed", tenant_managed()),
        ("selftest refused", selftest_refused()),
        ("admin state malformed", admin_state_malformed()),
        (
            "assignment malformed",
            assignment_malformed("network_policy"),
        ),
        ("rejected", rejected(super::DETAIL_HOST_ID_BOUNDS)),
    ]
}

#[cfg(feature = "test-util")]
#[expect(
    clippy::expect_used,
    reason = "a sample builder whose own preconditions fail should stop the suite"
)]
fn io_and_source_samples() -> Vec<(&'static str, Error)> {
    let bad_id = af_core::id::Uuid7::parse("malformed").expect_err("invalid fixture");
    let bad_row_id = af_core::id::Uuid7::parse("malformed").expect_err("invalid fixture");
    let bad_json =
        serde_json::from_str::<serde_json::Value>("{").expect_err("truncated JSON fails");
    let (entropy, control) = af_crypto::entropy::Entropy::new_mocked();
    control.fail_next();
    let bad_entropy = entropy
        .uuid_randomness()
        .expect_err("mocked entropy fails when instructed");
    vec![
        ("decision model identifier", decision_model_id(bad_id)),
        (
            "row malformed",
            row_malformed("runner.runners", "id")(bad_row_id),
        ),
        (
            "stored json",
            stored_json("runner.runners", "labels")(bad_json),
        ),
        ("entropy", Error::from(bad_entropy)),
        (
            "identifier",
            Error::from(af_core::id::Uuid7::parse("malformed").expect_err("invalid fixture")),
        ),
        (
            "datastore",
            afd_db::error::missing_url(afd_db::DbRole::Default).into(),
        ),
        (
            "turns",
            afd_turns::error::one_of_each_kind()
                .into_iter()
                .find(|(kind, _error)| *kind == "datastore")
                .map(|(_kind, error)| Error::from(error))
                .expect("the turns sample declares an outage kind"),
        ),
    ]
}
