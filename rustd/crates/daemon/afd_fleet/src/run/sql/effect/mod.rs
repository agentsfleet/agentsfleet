//! The statements a runner effect lands once with.
//!
//! The lock a call's retries share, its item's stored answer, a dead run's
//! answer to the same ask, the item written with it, and the calls a dead run
//! of the turn finished.
//!
//! Each names `loops.items` (`afd_db/schema/20261108125110_loops_items.sql`).

/// Holds one effect of a turn until the transaction ends.
///
/// `$1` the effect's key.
pub const LOCK_ITEM: &str = include_str!("lock_item.sql");

/// The answer a call's effect stored on its item.
///
/// `$1` run, `$2` the call's number.
pub const SELECT_ITEM_OUTPUT: &str = include_str!("select_item_output.sql");

/// Once-per-turn replay lookup: this run's own item at `(run_id, sequence)` or,
/// when absent, what a dead run of the turn stored for this run's next ask of
/// the same key.
///
/// `$1` run, `$2` the call's number, `$3` the effect's key, `$4` this run's fence.
pub const SELECT_EFFECT_REPLAY: &str = include_str!("select_effect_replay.sql");

/// Writes a call's item with its effect's answer.
///
/// `$1` id, `$2` workspace, `$3` fleet, `$4` run, `$5` turn, `$6` fence,
/// `$7` the call's number, `$8` kind, `$9` tool, `$10` status, `$11`
/// arguments as JSON text, `$12` output, `$13` its line count, `$14` the
/// effect's key.
pub const INSERT_ITEM: &str = include_str!("insert_item.sql");

/// The calls other runs of a turn finished, oldest first.
///
/// `$1` fleet, `$2` turn, `$3` the run taking it over.
pub const SELECT_FINISHED_CALLS: &str = include_str!("select_finished_calls.sql");
