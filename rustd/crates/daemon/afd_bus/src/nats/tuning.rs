//! Every NATS adapter limit in one value. Deployments run the defaults: the
//! daemon profile's `[nats]` section exposes none of them, and only tests
//! replace them through `Config::with_tuning`.

use std::time::Duration;

/// Adapter limits; deployments run [`Tuning::default`] and tests override
/// fields via [`super::Config::with_tuning`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tuning {
    /// Messages a slow local reader may fall behind before it is told how
    /// many it lost.
    pub channel_capacity: usize,
    /// Messages the client buffers per native subscription before it reports
    /// a slow consumer. The pump drains each at once, so only a stalled
    /// runtime fills it.
    pub subscription_capacity: usize,
    /// A seed that does not answer inside this window refuses boot.
    pub connect_timeout_ms: u64,
    /// A publish or flush that cannot reach the client inside this window
    /// fails and is owed a gap, so an outage costs a caller this, not a hang.
    pub publish_deadline_ms: u64,
    /// Subjects published this recently before a disconnect are owed a marker.
    pub debt_window_ms: u64,
    /// Subjects the debt names before one broadcast marker replaces them.
    pub debt_subjects_max: usize,
}

impl Default for Tuning {
    fn default() -> Self {
        Self {
            // limit: DM07
            channel_capacity: 4_096,
            // limit: DM07
            subscription_capacity: 4_096,
            // limit: DB08
            connect_timeout_ms: 5_000,
            // limit: DB08
            publish_deadline_ms: 250,
            debt_window_ms: 2_000,
            // limit: DB08
            debt_subjects_max: 4_096,
        }
    }
}

impl Tuning {
    /// The connect deadline.
    #[must_use]
    pub const fn connect_timeout(&self) -> Duration {
        Duration::from_millis(self.connect_timeout_ms)
    }

    /// The publish and flush deadline.
    #[must_use]
    pub const fn publish_deadline(&self) -> Duration {
        Duration::from_millis(self.publish_deadline_ms)
    }

    /// The window before a disconnect whose subjects are owed a marker.
    #[must_use]
    pub const fn debt_window(&self) -> Duration {
        Duration::from_millis(self.debt_window_ms)
    }
}

#[cfg(test)]
mod tests {
    use super::Tuning;

    #[test]
    fn the_defaults_match_their_durations() {
        let tuning = Tuning::default();
        assert_eq!(tuning.connect_timeout().as_millis(), 5_000);
        assert_eq!(tuning.publish_deadline().as_millis(), 250);
        assert_eq!(tuning.debt_window().as_millis(), 2_000);
    }
}
