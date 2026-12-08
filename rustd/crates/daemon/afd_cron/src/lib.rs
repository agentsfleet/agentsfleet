//! Fleet schedules: the stored intent, the scheduler it is reconciled against,
//! and the signed fire that wakes a fleet.
//!
//! # This daemon owns no timer, and that is the design
//!
//! Nothing here sleeps, ticks, or wakes on a clock. A schedule is INTENT stored
//! in Postgres and mirrored to an external scheduler, and a fleet runs when that
//! scheduler posts a signed callback to `/v1/ingress/qstash/schedules`. Two
//! daemons behind one load balancer therefore cannot double-fire a schedule,
//! because neither of them is counting — and a daemon that was down for an hour
//! does not wake up owing an hour of catch-up fires.
//!
//! ```text
//!   person ──► store          intent, claimed by the caller that will push it
//!                │
//!                ▼
//!              qstash         upsert / remove, and the answer classified
//!                │
//!                ▼
//!              finalize       fence released, synced or failed-with-a-reason
//!
//!   scheduler ──► verifier    HS256 over two keys, body bound into the token
//!                   │
//!                   ▼
//!                 fire        turn ledger row, at most once
//! ```
//!
//! # The two halves never share a decision
//!
//! [`validate`] and [`verifier`] decide with no datastore in reach, and
//! [`store`] reads and writes with no opinion about what is valid. That is what
//! keeps the grammar and the signature check provable without an environment —
//! and a grammar that needed a Postgres to test is one that goes untested.

// A dependency listed but unused is a supply-chain and compile-time cost with
// no offsetting benefit. Gated on `not(test)` because the test build links
// dev-dependencies into this same target.
#![cfg_attr(not(test), deny(unused_crate_dependencies))]
#![deny(clippy::self_named_module_files)]

mod credentials;
mod fire;
mod next;
mod run;
mod scheduler;
mod service;
mod store;

pub mod error;
pub mod model;
pub mod qstash;
pub mod sql;
pub mod timer;
pub mod upstream;
pub mod validate;
pub mod verifier;

pub use self::error::{Error, Result};
pub use self::fire::{ACTOR_PREFIX, Fire, Fired, schedule_actor};
pub use self::model::{DesiredStatus, Schedule, Source, SyncStatus};
pub use self::qstash::{Attempts, QStash};
pub use self::scheduler::Scheduler;
pub use self::service::{Reconciled, Released, Schedules as ScheduleService};
pub use self::store::{Change, EditRequest, FireTarget, NewSchedule, Refused, SYNC_RUN, Schedules};
pub use self::timer::{
    CancelCondition, ClaimedTimer, NewTimer, Timer, TimerDispatcher, TimerHandler, TimerOutcome,
    TimerStore, TimerType, TurnTimerHandler,
};
pub use self::upstream::{HEADER_SCHEDULE_ID, schedule_of, upstream_id};

pub use self::validate::Invalid;
pub use self::verifier::{SigningKeys, VerifiedFire};

/// Bindings the suites in other crates need, kept out of the production surface
/// (`RS-TESTCONST`).
#[cfg(feature = "test-util")]
pub mod test_util {
    /// The platform bag the scheduler's credentials are stored under.
    pub const QSTASH_BAG: &str = crate::credentials::QSTASH_BAG;
}
