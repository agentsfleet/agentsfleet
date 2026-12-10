//! `/v1/workspaces/{id}/fleets/{fleet_id}/schedules` — native PostgreSQL schedules.
//!
//! Every write commits `fleet.schedules` and `thread.timers` in one transaction
//! and emits a best-effort post-commit `af.timers.wake` hint on Core NATS.

pub(crate) mod read;
mod support;
pub(crate) mod write;

pub(crate) use self::read::{list, one, views};
pub(crate) use self::write::{create, patch, purge};

/// The scoped event a failed schedule read is logged under.
const EVENT_READ: &str = "schedule_read_failed";

/// The scoped event a failed schedule write is logged under.
const EVENT_WRITE: &str = "schedule_write_failed";

/// The refusal a body this route cannot read as a schedule earns.
const DETAIL_INVALID_BODY: &str = "The request body is not a schedule this daemon can read.";
