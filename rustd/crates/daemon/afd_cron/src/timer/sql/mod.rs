//! Parameterized PostgreSQL statements for `loops.timers`.

pub(super) const INSERT_TIMER: &str = include_str!("insert_timer.sql");
pub(super) const LOCK_GUARD_SCOPE: &str = include_str!("lock_guard_scope.sql");
pub(super) const ENSURE_SYSTEM_TIMER: &str = include_str!("ensure_system_timer.sql");
pub(super) const LIST_FLEET_TIMERS: &str = include_str!("list_fleet_timers.sql");
pub(super) const CANCEL_BARE_FLEET_TIMER: &str = include_str!("cancel_bare_fleet_timer.sql");
pub(super) const CANCEL_FLEET_TIMER: &str = include_str!("cancel_fleet_timer.sql");
pub(super) const CANCEL_SCHEDULE_TIMERS: &str = include_str!("cancel_schedule_timers.sql");
pub(super) const CANCEL_TASK_TIMERS: &str = include_str!("cancel_task_timers.sql");
pub(super) const CANCEL_TASK_TIMERS_BY_TYPE: &str = include_str!("cancel_task_timers_by_type.sql");
pub(super) const COUNT_TASK_TIMERS_BY_TYPE_PROMPT: &str =
    include_str!("count_task_timers_by_type_prompt.sql");
pub(super) const CANCEL_TIMER_BY_ID: &str = include_str!("cancel_timer_by_id.sql");
pub(super) const CLAIM_DUE_TIMERS: &str = include_str!("claim_due_timers.sql");
pub(super) const STAMP_FIRED: &str = include_str!("stamp_fired.sql");
pub(super) const MARK_FIRED_NOW: &str = include_str!("mark_fired_now.sql");
pub(super) const RESCHEDULE_CLAIMED: &str = include_str!("reschedule_claimed.sql");
pub(super) const RESCHEDULE_SYSTEM_CLAIM: &str = include_str!("reschedule_system_claim.sql");
pub(super) const RELEASE_CLAIMED: &str = include_str!("release_claimed.sql");
pub(super) const MARK_CANCELLED_RACE: &str = include_str!("mark_cancelled_race.sql");
pub(super) const NEXT_DUE_DELAY: &str = include_str!("next_due_delay.sql");
