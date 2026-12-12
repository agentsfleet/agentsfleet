//! Fleet schedules and durable PostgreSQL timers: stored intent in
//! `fleet.schedules`, active clock state in `loops.timers`, deterministic
//! Blake3 jitter for recurring crons, and multi-replica dispatch via
//! `TimerDispatcher`.
//!
//! ```text
//!   API / runner ──► Schedules (fleet.schedules + loops.timers in 1 tx)
//!                       │ post-commit NATS `af.timers.wake` hint
//!                       ▼
//!                  TimerDispatcher (FOR UPDATE SKIP LOCKED, MIN(fire_at) sleep)
//!                       │
//!                       ▼
//!                  TimerHandler ──► Turns::admit_runnable (at most once)
//! ```

#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

mod fire;
mod next;
mod run;
mod store;

pub mod error;
pub mod model;
pub mod sql;
#[cfg(feature = "test-util")]
pub mod testing;
pub mod timer;
pub mod validate;

pub use self::error::{Error, Result};
pub use self::fire::{ACTOR_PREFIX, Fire, Fired, schedule_actor};
pub use self::model::{DesiredStatus, Schedule, Source};
pub use self::store::{
    Change, EditRequest, FireTarget, NewSchedule, Refused, ScheduleCaps, Schedules,
};
pub use self::timer::{
    CancelCondition, ClaimedTimer, NewTimer, Timer, TimerDispatcher, TimerHandler, TimerOutcome,
    TimerStore, TimerType, TurnTimerHandler, mark_fired_before_wake,
};
pub use self::validate::Invalid;
