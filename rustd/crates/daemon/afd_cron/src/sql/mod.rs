//! Every statement this crate runs, schema-qualified and named (RULE NSQ).

/// Whether this fleet belongs to the workspace the caller was proven in.
pub const FLEET_IN_WORKSPACE: &str = include_str!("fleet_in_workspace.sql");

/// Takes the fleet's writer turn among its schedule writers, scoped to workspace.
pub const LOCK_FLEET_IN_WORKSPACE: &str = include_str!("lock_fleet_in_workspace.sql");

/// Counts total and fleet-authored schedules under a locked fleet row.
pub const COUNT_FOR_FLEET: &str = include_str!("count_for_fleet.sql");

/// One schedule of this fleet's, joined with its active `thread.timers.fire_at`.
pub const SELECT_ONE: &str = include_str!("select_one.sql");

/// Locks one scoped schedule row while checking conditional edits.
pub(crate) const LOCK_ONE: &str = include_str!("lock_one.sql");

/// This fleet's schedules, oldest first, joined with active `thread.timers.fire_at`.
pub const LIST_FOR_FLEET: &str = include_str!("list_for_fleet.sql");

/// Writes a new native schedule row.
pub const INSERT: &str = include_str!("insert.sql");

/// Applies a partial change (`COALESCE`) and bumps `resource_version`.
pub const UPDATE_CHANGE: &str = include_str!("update_change.sql");

/// Deletes a schedule row directly (`ON DELETE CASCADE` removes linked timers).
pub const DELETE_ONE: &str = include_str!("delete_one.sql");

/// Resolves a schedule and its fleet status for manual run-now execution.
pub const FIRE_TARGET: &str = include_str!("fire_target.sql");

/// Counts stored schedule states and overdue one-shot timers for metrics export.
pub const HEALTH: &str = include_str!("health.sql");

#[cfg(test)]
mod tests;
