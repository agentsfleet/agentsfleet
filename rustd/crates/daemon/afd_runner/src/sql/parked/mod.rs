//! `runner.parks` as a runner's beat reconciles it.
//!
//! Scoped to the beating runner: a park is cleared only on a thread whose
//! `runner_id` is that runner, and a fleet counts as still parked only where
//! it is.

/// Reconciles `$1`'s parked sandboxes in one statement.
///
/// Clears every park `$1` holds that `$2` leaves out (unless written inside
/// `$3` and `$4` is false), and answers the fleets in `$2` that `$1` should
/// release. An active fleet keeps its park on `$1` through the handoff to a
/// live chat run on that runner, even after issuance consumes the park row.
///
/// A runner lists every fleet it parks a sandbox for on each beat, so a fleet
/// missing from `$2` is parked nowhere, and deleting its `runner.parks` row
/// lets other runners claim that fleet. The runner lists its parks before its
/// beat goes out, so a report that commits a park in between reaches a beat
/// that leaves it out: a park written within `$3` is left to the next beat,
/// which clears it if the list still leaves it out. A closing runner's list is
/// final (`$4`): it has ended every park and parks no more, so nothing it
/// reported can still stand.
///
/// The `DELETE` CTE and outer `SELECT` touch strictly disjoint thread sets
/// (`NOT (thread_id = ANY($2))` vs `thread_id = ANY($2)`), and PostgreSQL
/// always executes a data-modifying CTE to completion even when `$2` is empty.
///
/// `$1` runner, `$2` listed fleet ids, `$3` the heartbeat interval, `$4`
/// whether the list is final (`closing`), `$5` the active fleet status,
/// `$6` the active run status.
pub const RECONCILE_PARKS: &str = include_str!("reconcile_parks.sql");
