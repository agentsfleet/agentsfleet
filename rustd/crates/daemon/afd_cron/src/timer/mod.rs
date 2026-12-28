//! Durable PostgreSQL timers (`loops.timers`), deterministic Blake3 jitter,
//! and multi-replica [`TimerDispatcher`].

pub mod claim;
mod claim_completion;
pub mod dispatcher;
pub mod handler;
pub mod jitter;
mod listing;
pub mod model;
mod rearm;
mod sql;
pub mod store;
mod system;

pub use self::claim::mark_fired_before_wake;
pub use self::dispatcher::{DEFAULT_WAKE_DEBOUNCE, TimerDispatcher};
pub use self::handler::{TimerHandler, TimerOutcome, TurnTimerHandler};
pub use self::jitter::{MAX_JITTER, jitter_offset, next_cron_fire};
pub use self::model::{CancelCondition, ClaimedTimer, NewTimer, Timer, TimerType};
pub use self::store::TimerStore;
