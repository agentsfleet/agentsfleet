//! Stored vocabulary for `thread.timers` shared across `afd_turns`, `afd_cron`,
//! `afd_fleet`, `afd_approval`, `afd_gateway`, and `afd_api_runner`.
//!
//! Single ownership site (`RULE UFS`, `STS`): PostgreSQL carries no `CHECK (col IN (...))`
//! or string `DEFAULT` literals; every query binds these constants directly.

/// Stored spellings of `thread.timers.timer_type`.
pub mod timer_type {
    /// Agent or user one-shot sleep timer.
    pub const ONE_SHOT: &str = "one_shot";
    /// Recurring cron schedule backed by `fleet.schedules`.
    pub const CRON: &str = "cron";
    /// Out-of-transaction durable-task external wait recheck.
    pub const WAIT_RECHECK: &str = "wait_recheck";
    /// Multi-replica runner lease expiry reaper.
    pub const LEASE_REAPER: &str = "lease_reaper";
    /// Periodic expired durable-task sweeper.
    pub const EXPIRED_TASK_SWEEP: &str = "expired_task_sweep";
    /// Periodic expired approval-gate sweeper.
    pub const APPROVAL_SWEEP: &str = "approval_sweep";
    /// Exponential backoff retry after transient `HeadRefresh::Unavailable`.
    pub const HEAD_REFRESH_RETRY: &str = "head_refresh_retry";
}

/// Stored spellings of `thread.timers.cancel_condition`.
pub mod cancel_condition {
    /// Timer never cancels early on incoming turns.
    pub const NEVER: &str = "never";
    /// Any newly admitted turn on the thread cancels this timer atomically.
    pub const ANY: &str = "any";
    /// A newly admitted turn carrying matching `sender_id` cancels this timer atomically.
    pub const SENDER: &str = "sender";
}
