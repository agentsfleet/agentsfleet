//! Deterministic timers and recurring schedules for tests.

mod clock;
mod scheduler;

pub use self::clock::FakeClock;
pub use self::scheduler::{FakeScheduler, FiredEntry, ScheduledEntry};
