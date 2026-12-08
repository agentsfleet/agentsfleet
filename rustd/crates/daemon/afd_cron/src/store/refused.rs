//! Why a create or a fleet's edit was refused, and what each refusal tells a
//! caller.

use af_core::error_code::{self, ErrorCode};

/// The sentence a fleet that is not in the caller's workspace earns.
pub(crate) const DETAIL_NOT_FOUND: &str = "No schedule with that identifier belongs to this fleet.";

/// The sentence a fleet at its schedule ceiling earns.
pub(crate) const DETAIL_TOO_MANY: &str = "This fleet already holds as many schedules as it may.";

/// The sentence a fleet at its own cap earns.
pub(crate) const DETAIL_FLEET_CAP: &str =
    "This fleet already holds as many schedules as it may create itself.";

/// The sentence a run that no longer holds its fleet earns.
pub(crate) const DETAIL_UNHELD: &str =
    "This run no longer holds the fleet, so nothing was written.";

/// The `current_state` a refusal at a ceiling names.
pub(crate) const STATE_AT_CAPACITY: &str = "at_capacity";
/// The `current_state` a write from a superseded run names.
pub(crate) const STATE_SUPERSEDED: &str = "superseded";

/// Why a create or guarded write was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    /// The fleet is not in the workspace the caller was proven in.
    NoSuchFleet,
    /// The fleet reached its total schedule limit (`UZ-SCHED-003`).
    TooMany,
    /// The fleet reached its fleet-authored schedule cap (`UZ-SCHED-009`).
    FleetCapReached,
    /// The run a fleet's write came under no longer holds the fleet (`UZ-RUN-005`).
    Unheld,
}

impl Refused {
    /// The registry code this refusal answers with.
    #[must_use]
    pub const fn code(self) -> ErrorCode {
        match self {
            Self::NoSuchFleet => error_code::SCHEDULE_NOT_FOUND,
            Self::TooMany => error_code::SCHEDULE_LIMIT_REACHED,
            Self::FleetCapReached => error_code::SCHEDULE_CAP_REACHED,
            Self::Unheld => error_code::RUN_STALE_FENCING_TOKEN,
        }
    }

    /// The state a 409 names as what forbade the create, or `None` for 404.
    #[must_use]
    pub const fn current_state(self) -> Option<&'static str> {
        match self {
            Self::NoSuchFleet => None,
            Self::TooMany | Self::FleetCapReached => Some(STATE_AT_CAPACITY),
            Self::Unheld => Some(STATE_SUPERSEDED),
        }
    }

    /// The sentence the caller is told.
    #[must_use]
    pub const fn detail(self) -> &'static str {
        match self {
            Self::NoSuchFleet => DETAIL_NOT_FOUND,
            Self::TooMany => DETAIL_TOO_MANY,
            Self::FleetCapReached => DETAIL_FLEET_CAP,
            Self::Unheld => DETAIL_UNHELD,
        }
    }
}
