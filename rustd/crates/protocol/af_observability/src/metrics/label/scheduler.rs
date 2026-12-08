//! Closed scheduler decisions; no schedule identifiers become series.
use super::closed_set;
closed_set! {
    /// Terminal answer to one verified callback.
    FireOutcome {
        /// New work was admitted.
        Accepted => "accepted",
        /// An earlier callback already admitted the work.
        Replayed => "replayed",
        /// A paused schedule or fleet was skipped.
        Skipped => "skipped",
        /// The callback names no current schedule.
        Stale => "stale",
        /// A dependency refused processing.
        Failed => "failed",
        /// The caller stopped before an answer.
        Cancelled => "cancelled"
    }
}
closed_set! {
    /// Completed reconciliation decisions.
    SyncOutcome {
        /// Upstream and stored intent agree.
        Synced => "synced",
        /// The upstream rejected its update.
        Failed => "failed",
        /// A newer fence owns the row.
        Superseded => "superseded",
        /// A deletion or pause removed the upstream schedule.
        Removed => "removed",
        /// A one-shot missed its registered instant.
        Expired => "expired",
        /// The datastore refused the reconciliation.
        Error => "error"
    }
}
closed_set! {
    /// Seven independently counted schedule states.
    ScheduleState {
        /// Active intent.
        Active => "active",
        /// Paused intent.
        Paused => "paused",
        /// Pending removal.
        Deleting => "deleting",
        /// Upstream agrees.
        Synced => "synced",
        /// Reconciliation holds a live or expired fence.
        Syncing => "syncing",
        /// Last upstream update failed.
        Failed => "failed",
        /// An active one-shot is overdue.
        OverdueOnce => "overdue_once"
    }
}
closed_set! {
    /// Bounded `thread.timers.timer_type` label spellings.
    TimerType {
        /// Agent or user one-shot sleep timer.
        OneShot => "one_shot",
        /// Native recurring cron schedule backed by `fleet.schedules`.
        Cron => "cron",
        /// Out-of-transaction durable-task external wait recheck.
        WaitRecheck => "wait_recheck",
        /// Multi-replica runner lease expiry reaper.
        LeaseReaper => "lease_reaper",
        /// Periodic expired durable-task sweeper.
        ExpiredTaskSweep => "expired_task_sweep",
        /// Periodic expired approval-gate sweeper.
        ApprovalSweep => "approval_sweep",
        /// Exponential backoff retry after transient `HeadRefresh::Unavailable`.
        HeadRefreshRetry => "head_refresh_retry"
    }
}
closed_set! {
    /// Bounded resolution outcomes for `agentsfleet_timers_fired_total`.
    TimerOutcome {
        /// The claimed timer fired and dispatched its handler.
        Fired => "fired",
        /// The owning fleet or task was no longer runnable when the timer fired.
        CancelledRace => "cancelled_race",
        /// A bounded recurring cron reached `max_iterations` and retired.
        Exhausted => "exhausted"
    }
}
closed_set! {
    /// Bounded `exact_timing` boolean label spellings for timer lag histograms.
    TimerExactTiming {
        /// Jittered default schedule timing.
        False => "false",
        /// Exact wall-clock boundary without jitter.
        True => "true"
    }
}
