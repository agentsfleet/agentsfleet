//! Statements owned by the turns ledger; explicit parameters at each caller.

/// Locks the fleet, answers a repeat or admits, in one statement.
pub(crate) const ADMIT_ONE: &str = include_str!("admit_one.sql");
/// Pre-locks `fleet.fleets` (`FOR KEY SHARE`) then its chat `loops.threads` row
/// (`FOR NO KEY UPDATE`) before a guarded intake's `Precondition::holds`.
pub(crate) const LOCK_CHAT_SCOPE: &str = include_str!("lock_chat_scope.sql");
/// Stages an internal turn without locking `fleet.fleets`.
pub(crate) const STAGE_WITHOUT_FLEET_LOCK: &str = include_str!("stage_without_fleet_lock.sql");
/// What a steer's disposition is named from, read after its turn.
pub(crate) const RUN_FACTS: &str = include_str!("run_facts.sql");
pub(crate) const SELECT_BACKLOG: &str = include_str!("select_backlog.sql");
pub(crate) const SELECT_REPEATED: &str = include_str!("select_repeated.sql");
/// The report reads the admitted reply destination on its existing transaction.
pub const SELECT_REPLY_DESTINATION: &str = include_str!("select_reply_destination.sql");
