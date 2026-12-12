//! The statement a raised gate is written through.
//!
//! A gate is PENDING while `resolved_at` is NULL — the schema's one marker
//! (`afd_db/schema/20261108122600_fleet_approvals.sql`) — and every
//! instant on it is the database's: the row is stamped `now()`, and its
//! deadline is `clock_timestamp()` plus the caller's window, enforced by the
//! `ApprovalSweep` system timer. The resolve is the tenant plane's.

/// Raise one approval gate, in the `pending` state a human answers out of,
/// and return its database-stamped `expires_at` so the caller can arm the
/// `ApprovalSweep` system timer inside the same transaction.
///
/// `detail` is a literal `''` rather than a bind because a pending gate has no
/// resolution note — the resolve's job, and it is the tenant plane's, not this
/// crate's — and the column is `NOT NULL`. `resolved_at`, `resolved_by` and
/// `resolved_by_name` are left NULL: that is what pending means.
///
/// `$1` gate row, `$2` fleet, `$3` workspace, `$4` action, `$5` tool,
/// `$6` action name, `$7` type, `$8` proposed action, `$9` evidence,
/// `$10` blast radius, `$11` deadline window, `$12` status, `$13` turn.
pub const INSERT_GATE: &str = include_str!("insert_gate.sql");
