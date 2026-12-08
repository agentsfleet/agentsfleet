//! Run bookkeeping on `thread.threads` and `thread.runs`, keyed by a thread's
//! or a run's id. A thread's id is its fleet's, and a run reaches its thread
//! through `fleet_id`.
//!
//! # Where the fleet keeps a fused statement instead
//!
//! The fleet's assignment, issue, and report each run ONE statement that
//! does this bookkeeping beside the fleet's own rows
//! (`../run/assign_turn_head.sql`, `../run/insert_run_with_turn.sql`,
//! `../commit_report.sql`), so a fleet chat pays one round trip for each.

/// Assigns a fleet's thread, bumping the monotonic fence.
///
/// `$1` fleet, `$2` runner, `$3` the run lifetime, `$4` how long a silent
/// runner stays live, `$5` the runner status that may run.
///
/// Answers no row when a live runner still holds the thread: that absence is
/// the taken verdict, not an error. While `runner.parks.expires_at` is in the future
/// and its keeper can still run, only the keeper wins, and the keeper's own
/// assignment keeps the park. `prior` reads the park before the statement changes
/// it, so the caller can tell an assignment on a parked thread from one on an unparked
/// thread. One `clock_timestamp()` reading decides every deadline.
///
/// The fleet's production assignment runs this upsert as the `won_thread` step of
/// `assign_turn_head.sql`; the test seam `Runs::assign` runs it alone.
pub const ASSIGN_THREAD: &str = include_str!("assign_thread.sql");

/// Releases a thread, fencing-guarded so only the current holder can free it,
/// and records whether that holder keeps the owner's sandbox parked.
///
/// `$1` thread, `$2` fence, `$3` when the runner asked its park to lapse (NULL
/// for none), `$4` the longest park. The park written is the ask capped at one
/// `$4` window from `clock_timestamp()`, and none when the ask is already past.
/// The freed deadline is written one millisecond behind the clock: a
/// `TIMESTAMPTZ(3)` column rounds, and a deadline rounded up past the instant
/// an assignment reads a moment later would leave a released thread looking held.
///
/// The guard is load-bearing: a holder superseded by a reassignment would otherwise
/// free the current holder's thread and hand one owner's work to two runners.
/// Idempotent: a no-op once the token has moved on.
pub const RELEASE_THREAD: &str = include_str!("release_thread.sql");

/// [`RELEASE_THREAD`] for an assignment that held nothing. `$1` thread, `$2` fence.
///
/// It drops the sticky hint too, or an owner whose pass keeps stopping sorts
/// first for that runner on every poll, starving the rest. A thread still parked
/// keeps its hint: the hint names the keeper, and the park steers the owner's
/// next work there.
pub const RELEASE_RUNLESS_THREAD: &str = include_str!("release_runless_thread.sql");

/// The park a settled run's report recorded, while it is still live.
///
/// `$1` run, `$2` runner, `$3` the reported status. A receipt read never
/// renews or recreates a park after a later issue consumed it.
pub const REPORT_PARK: &str = include_str!("report_park.sql");
