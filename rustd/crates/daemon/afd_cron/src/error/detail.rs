//! The sentence each failure tells a caller, named so a suite can assert one
//! without respelling it.

/// The detail for a database that cannot be reached.
pub(crate) use af_core::error::DETAIL_DATABASE_UNAVAILABLE as DATABASE_UNAVAILABLE;

/// The detail for a database that answered with an error.
pub(crate) use af_core::error::DETAIL_DATABASE_ERROR as DATABASE_ERROR;

/// The detail for an operation that failed for any other reason.
pub(crate) use af_core::error::DETAIL_OPERATION_FAILED as OPERATION_FAILED;

/// A schedule edit names at least one of its own fields.
pub const INVALID_PATCH: &str =
    "Send at least one of cron, timezone, message, status, exact_timing, max_iterations or daemon.";
/// A conditional edit requires the schedule tag from its last read.
pub const TAG_REQUIRED: &str = "Send the current schedule tag in If-Match.";
/// The caller must read the schedule again before replacing its intent.
pub const TAG_STALE: &str = "This schedule changed. Read it again before editing.";
