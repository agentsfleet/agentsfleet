//! Per-fleet schedule caps, bounded by the 100-row list page.

/// Maximum schedules allowed on one fleet, split between fleet-authored and total.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScheduleCaps {
    /// Maximum schedules a fleet may author itself (`source = 'fleet'`).
    pub max_fleet_authored_per_fleet: u32,
    /// Maximum total schedules (`api` + `fleet`) one fleet may hold.
    pub max_total_per_fleet: u32,
}

impl ScheduleCaps {
    /// Default fleet-authored schedule cap (`[schedules] max_fleet_authored_per_fleet`).
    pub const DEFAULT_MAX_FLEET_AUTHORED_PER_FLEET: u32 = 16;
    /// Default total schedule cap (`[schedules] max_total_per_fleet`).
    pub const DEFAULT_MAX_TOTAL_PER_FLEET: u32 = 64;
    /// Hard page ceiling matching the 100-row schedule list page.
    pub const MAX_BOUND: u32 = 100;

    /// Builds validated schedule caps.
    ///
    /// Returns `None` when either cap is zero, exceeds [`Self::MAX_BOUND`], or
    /// `max_fleet_authored_per_fleet > max_total_per_fleet`.
    #[must_use]
    pub const fn new(max_fleet_authored_per_fleet: u32, max_total_per_fleet: u32) -> Option<Self> {
        if max_fleet_authored_per_fleet == 0
            || max_total_per_fleet == 0
            || max_total_per_fleet > Self::MAX_BOUND
            || max_fleet_authored_per_fleet > max_total_per_fleet
        {
            return None;
        }
        Some(Self {
            max_fleet_authored_per_fleet,
            max_total_per_fleet,
        })
    }
}

impl Default for ScheduleCaps {
    fn default() -> Self {
        Self {
            max_fleet_authored_per_fleet: Self::DEFAULT_MAX_FLEET_AUTHORED_PER_FLEET,
            max_total_per_fleet: Self::DEFAULT_MAX_TOTAL_PER_FLEET,
        }
    }
}
