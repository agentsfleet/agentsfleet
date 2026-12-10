//! The native PostgreSQL schedule store: every mutation keeps `fleet.schedules`
//! and `thread.timers` synchronized inside a single transaction (`SQL-ONEFACT`).

use af_core::id::Uuid7;
use af_crypto::entropy::Entropy;
use afd_bus::{Handle, Subject};
use afd_db::Db;
use jiff::Timestamp;
use sqlx::PgConnection;

use crate::error::Result;
use crate::model::{DesiredStatus, Schedule};
use crate::timer::{CancelCondition, NewTimer, TimerStore, TimerType, next_cron_fire};

mod caps;
mod change;
mod create;
mod decode;
mod edit;
mod guarded;
mod health;
pub(crate) mod history;
mod input;
mod read;
pub(crate) mod refused;
mod target;

pub use self::caps::ScheduleCaps;
pub use self::edit::EditRequest;
pub use self::input::{Change, FireTarget, NewSchedule};
pub use self::refused::Refused;
pub(crate) use self::target::load_fire_target;

const CONTEXT_READ: &str = "read a schedule";
const CONTEXT_WRITE: &str = "write a schedule";
const EVENT_WAKE_FAILED: &str = "schedule_timer_wake_publish_failed";

/// The schedules table, over an already-connected pool.
#[derive(Debug, Clone)]
pub struct Schedules {
    database: Db,
    entropy: Entropy,
    caps: ScheduleCaps,
    bus: Option<Handle>,
    streams: Option<afd_turns::view::activity::Notices>,
}

impl Schedules {
    /// Binds the store to an already-connected pool with default caps (16 fleet / 64 total).
    #[must_use]
    pub const fn new(database: Db, entropy: Entropy) -> Self {
        Self {
            database,
            entropy,
            caps: ScheduleCaps {
                max_fleet_authored_per_fleet: ScheduleCaps::DEFAULT_MAX_FLEET_AUTHORED_PER_FLEET,
                max_total_per_fleet: ScheduleCaps::DEFAULT_MAX_TOTAL_PER_FLEET,
            },
            bus: None,
            streams: None,
        }
    }

    /// Configures per-fleet schedule caps (`[schedules]` TOML section).
    #[must_use]
    pub const fn with_caps(mut self, caps: ScheduleCaps) -> Self {
        self.caps = caps;
        self
    }

    /// Attaches the NATS bus handle for post-commit `af.timers.wake` hints.
    #[must_use]
    pub fn with_bus(mut self, bus: Handle) -> Self {
        self.bus = Some(bus);
        self
    }

    /// Shares the existing history publisher with schedule mutations.
    #[must_use]
    pub fn with_activity_notices(mut self, notices: afd_turns::view::activity::Notices) -> Self {
        self.streams = Some(notices);
        self
    }

    /// Configured schedule caps.
    #[must_use]
    pub const fn caps(&self) -> ScheduleCaps {
        self.caps
    }

    /// The database pool backing this schedule store.
    #[must_use]
    pub const fn database(&self) -> &Db {
        &self.database
    }

    /// The entropy source backing identifier minting.
    #[must_use]
    pub const fn entropy(&self) -> &Entropy {
        &self.entropy
    }

    pub(crate) fn mint(&self, now: Timestamp) -> Result<Uuid7> {
        Ok(self.entropy.uuid7(now)?)
    }

    /// Cancels any active timer for `schedule` and, when `schedule.desired_status`
    /// is [`DesiredStatus::Active`], inserts a fresh `thread.timers` row in the same
    /// PostgreSQL transaction. Updates `schedule.next_fire_at` in place.
    pub(crate) async fn sync_timer_on(
        &self,
        conn: &mut PgConnection,
        workspace: &Uuid7,
        schedule: &mut Schedule,
        now: Timestamp,
    ) -> Result<()> {
        TimerStore::cancel_for_schedule(conn, &schedule.schedule_id).await?;
        if schedule.desired_status != DesiredStatus::Active {
            schedule.next_fire_at = None;
            return Ok(());
        }
        let timer_id = self.mint(now)?;
        let Some(fire_at) = next_cron_fire(
            &timer_id,
            0,
            &schedule.cron,
            &schedule.timezone,
            now,
            schedule.exact_timing,
        ) else {
            schedule.next_fire_at = None;
            return Ok(());
        };
        let timer_type = if schedule.once {
            TimerType::OneShot
        } else {
            TimerType::Cron
        };
        let max_iterations = schedule.max_iterations.and_then(|v| u32::try_from(v).ok());
        let inserted = TimerStore::insert_on(
            conn,
            &self.entropy,
            NewTimer {
                id: Some(&timer_id),
                workspace_id: Some(workspace),
                fleet_id: Some(&schedule.fleet_id),
                thread_id: Some(&schedule.fleet_id),
                schedule_id: Some(&schedule.schedule_id),
                durable_task_id: None,
                timer_type,
                prompt: &schedule.message,
                fire_at,
                cancel_condition: CancelCondition::Never,
                cancel_sender_id: None,
                cron_expression: Some(&schedule.cron),
                timezone: Some(&schedule.timezone),
                exact_timing: schedule.exact_timing,
                max_iterations,
                daemon: schedule.daemon,
                created_by_run_id: None,
            },
        )
        .await?;
        schedule.next_fire_at = Some(inserted.fire_at);
        Ok(())
    }

    /// Emits a best-effort post-commit `af.timers.wake` hint when a bus is attached.
    pub(crate) async fn notify_timer_wake(&self) {
        let Some(bus) = &self.bus else {
            return;
        };
        if let Err(failure) = bus.publish(&Subject::TimersWake, "").await {
            let reason = failure.reason();
            let event = EVENT_WAKE_FAILED;
            tracing::warn!(reason, event);
        }
    }
}
