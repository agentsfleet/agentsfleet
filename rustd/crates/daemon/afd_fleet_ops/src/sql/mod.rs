//! Every statement the operator projections run: `thread.runs` joined to the
//! `thread.turns` and `fleet.fleets` rows it names.
//!
//! Each is a `.sql` file beside this module, schema-qualified (RULE NSQ), and
//! checked against the rebuilt schema by `afd_db`'s
//! `test_every_sql_file_prepares`. Every one filters the same way: `workspace`
//! when set, and `fleet` as an identifier or a case-insensitive name when set.

/// The runner's fleet-filtered run total, or no row when the runner does not
/// exist, so an unknown runner and an empty history answer differently.
///
/// `$1` runner · `$2` workspace or NULL · `$3` fleet id or name · `$4` parsed
/// fleet id or NULL.
pub(crate) const SELECT_RUNNER_RUN_TOTAL: &str = include_str!("select_runner_run_total.sql");

/// The runner's unfiltered run total without joining `fleet.fleets`, so
/// generic plans stay on an index-only scan over `loops.runs`.
///
/// `$1` runner.
pub(crate) const SELECT_RUNNER_RUN_TOTAL_UNFILTERED: &str =
    include_str!("select_runner_run_total_unfiltered.sql");

/// The runner's workspace-filtered run total without joining `fleet.fleets`,
/// so generic plans index-only scan `(runner_id, workspace_id, ...)`.
///
/// `$1` runner · `$2` workspace.
pub(crate) const SELECT_RUNNER_RUN_TOTAL_BY_WORKSPACE: &str =
    include_str!("select_runner_run_total_by_workspace.sql");

/// The `created_at` of the cursor run, when it sits inside the filtered
/// history; no row otherwise.
///
/// `$1` cursor run · `$2` runner · `$3` workspace or NULL · `$4` fleet id or
/// name or NULL.
pub(crate) const SELECT_RUNNER_RUN_CURSOR: &str = include_str!("select_runner_run_cursor.sql");

/// One page of the runner's filtered history, newest first.
///
/// `$1` runner · `$2` workspace or NULL · `$3` fleet id or name or NULL · `$4`
/// page size · `$5` and `$6` the boundary's `created_at` and id, both NULL for
/// the first page, where the boundary falls back to `infinity` so the one
/// statement seeks `idx_runs_runner_id_created_at_id` either way. A run is
/// a reassignment when an earlier fencing token held the same event.
pub(crate) const SELECT_RUNNER_RUN_PAGE: &str = include_str!("select_runner_run_page.sql");
