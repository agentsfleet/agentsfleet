//! Operator-plane runner and history reads.
//!
//! Each list read returns its page and total in one autocommit statement, so
//! total and page share one MVCC snapshot with no transaction wrapper. The
//! list and detail reads answer `statement_timestamp()` beside each row, so
//! liveness is derived against the database's clock: the same instant the
//! live-run test inside the statement used, rather than a second clock read
//! in the daemon a few milliseconds later.

/// First runner page and scoped total in one statement. `$1` the active run
/// status, `$2` the page size, `$3` tenant, `$4` whether platform-wide.
pub const LIST_RUNNERS_FIRST: &str = include_str!("list_runners_first.sql");

/// Runner page strictly after a composite cursor, with scoped total in one
/// statement. `$1` active run status, `$2` and `$3` cursor, `$4` page size,
/// `$5` tenant, `$6` whether platform-wide.
pub const LIST_RUNNERS_AFTER: &str = include_str!("list_runners_after.sql");

/// One runner with its current work counts. `$1` runner, `$2` the active run
/// status, `$3` the caller's tenant, `$4` whether the caller sees every tenant.
pub const RUNNER_DETAIL: &str = include_str!("runner_detail.sql");

/// First event page, runner existence check, and filtered total in one
/// statement. `$1` runner, `$2` types or NULL, `$3` and `$4` inclusive window,
/// `$5` page size.
pub const LIST_EVENTS_FIRST: &str = include_str!("list_events_first.sql");

/// Event page strictly after a composite cursor, with runner existence check
/// and filtered total in one statement. `$1`..`$4` filter, `$5` and `$6`
/// cursor, `$7` page size.
pub const LIST_EVENTS_AFTER: &str = include_str!("list_events_after.sql");
