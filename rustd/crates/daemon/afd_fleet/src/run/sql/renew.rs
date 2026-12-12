//! Scoped reads for mid-run usage accounting (`Up::UsageReport`).

/// The run a usage report names, scoped to the runner presenting it, together
/// with its fencing token, live thread fence, and host-connection heartbeat status.
///
/// `$1` run, `$2` runner.
pub const SELECT_RUN_FOR_RENEW: &str = include_str!("select_run_for_renew.sql");

/// Same ownership and heartbeat read with `FOR SHARE OF l` for mid-run usage reports,
/// serializing behind concurrent cancellation or expiry with zero updates to `thread.runs`.
///
/// `$1` run, `$2` runner.
pub const SELECT_RUN_FOR_USAGE: &str = include_str!("select_run_for_usage.sql");

/// Highest provider-request sequence durably recorded for one run and line kind.
///
/// `$1` run, `$2` line kind (`model`).
pub const SELECT_RECORDED_THROUGH: &str =
    "SELECT MAX(seq)::bigint FROM billing.usage_events WHERE run_id = $1 AND kind = $2";

/// Point-lookup query proving a run's owning turn, fleet, and effective heartbeat expiry.
///
/// `$1` run, `$2` runner.
pub const ORIGINAL_REQUEST_OWNER: &str = include_str!("original_request_owner.sql");
