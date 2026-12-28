//! Scoped reads for mid-run usage accounting (`Up::UsageReport`).

/// The run a usage report names, scoped to the runner presenting it, together
/// with its fencing token, live thread fence, and host-connection heartbeat status.
///
/// `$1` run, `$2` runner.
pub const SELECT_RUN_FOR_RENEW: &str = include_str!("select_run_for_renew.sql");

/// Ownership and heartbeat read (`FOR SHARE OF l`) for empty-line usage reports.
///
/// Projects `recorded_through` in the same round-trip while staying compatible
/// with concurrent `FOR SHARE` locks.
///
/// `$1` run, `$2` runner, `$3` line kind (`model`).
pub const SELECT_RUN_FOR_USAGE: &str = include_str!("select_run_for_usage.sql");

/// Ownership, heartbeat, and settlement scope read (`FOR NO KEY UPDATE OF l`).
///
/// Collapses the run lookup and `original_request_owner` into one locked
/// round-trip for mid-run usage writes.
///
/// `$1` run, `$2` runner.
pub const SELECT_RUN_FOR_USAGE_WRITE: &str = include_str!("select_run_for_usage_write.sql");

/// Highest provider-request sequence durably recorded for one run and line kind.
///
/// `$1` run, `$2` line kind (`model`).
pub const SELECT_RECORDED_THROUGH: &str =
    "SELECT MAX(seq)::bigint FROM billing.usage_events WHERE run_id = $1 AND kind = $2";

/// Point-lookup query proving a run's owning turn, fleet, and effective heartbeat expiry.
///
/// `$1` run, `$2` runner.
pub const ORIGINAL_REQUEST_OWNER: &str = include_str!("original_request_owner.sql");
