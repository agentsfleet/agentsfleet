//! Every statement the operator projections run: `loops.runs` joined to the
//! `loops.done_turns`/`loops.active_turns`, `billing.usage_events`, and
//! `fleet.fleets` rows it names.
//!
//! Each is a `.sql` file beside this module, schema-qualified (RULE NSQ), and
//! checked against the rebuilt schema by `afd_db`'s
//! `test_every_sql_file_prepares`.

/// Filtered total, cursor validation, and one newest-first page of a runner's
/// run history in a single autocommit MVCC statement.
///
/// `$1` runner · `$2` workspace or NULL · `$3` fleet id or name or NULL ·
/// `$4` parsed fleet id or NULL · `$5` `starting_after` cursor run id or NULL ·
/// `$6` page limit + 1.
pub(crate) const SELECT_RUNNER_RUNS_PAGE: &str = include_str!("select_runner_runs_page.sql");
