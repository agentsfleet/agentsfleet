//! Statements owned by the task lifecycle, with the run owner reused.

pub(super) const RUN: &str = include_str!("sql/run.sql");
pub(super) const REPLAY_RUN: &str = include_str!("sql/replay_run.sql");
pub(super) const LOCK_SOURCE: &str = include_str!("sql/lock_source.sql");
pub(super) const REPLAY: &str = include_str!("sql/replay.sql");
pub(super) const INSERT_ITEM: &str = include_str!("sql/insert_item.sql");
pub(super) const INSERT_DURABLE_TASK: &str = include_str!("sql/insert_durable_task.sql");
pub(super) const FIND_ACTIVE_BY_TARGET: &str = include_str!("sql/find_active_by_target.sql");
pub(super) const READ: &str = include_str!("sql/read.sql");
pub(super) const LOCK_DURABLE_TASK: &str = include_str!("sql/lock_durable_task.sql");
pub(super) const CONTROL: &str = include_str!("sql/control.sql");

pub(crate) const RUN_SCOPE: &str = include_str!("sql/run_scope.sql");
pub(crate) const LOCK_SCOPE: &str = include_str!("sql/lock_scope.sql");
pub(super) const LOCK_ISSUE_SCOPE: &str = include_str!("sql/lock_issue_scope.sql");
pub(super) const LOCK_WORKSPACE: &str = include_str!("checkpoint/sql/lock_workspace.sql");
pub(super) const LOCK_WORKSPACE_STORAGE: &str =
    include_str!("checkpoint/sql/lock_workspace_storage.sql");
pub(crate) const PAGES_ALLOCATE: &str = include_str!("checkpoint/sql/pages_allocate.sql");
pub(super) const LOCK_SCOPE_THREAD: &str = include_str!("sql/lock_scope_thread.sql");
pub(super) const LOCK_SCOPE_WITH_THREADS: &str = include_str!("sql/lock_scope_with_threads.sql");

pub(super) const BIND_TURN: &str = include_str!("sql/bind_turn.sql");

pub(super) const CONTROL_ORIGIN: &str = include_str!("sql/control_origin.sql");
pub(super) const LOCK_ACTIVE_TASK_RUNS: &str = include_str!("sql/lock_active_task_runs.sql");
pub(super) const CANCEL_ACTIVE_TASK_RUNS: &str = include_str!("sql/cancel_active_task_runs.sql");
