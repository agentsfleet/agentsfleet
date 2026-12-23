//! The deadline a turn is read under. A caller with an earlier one of its own
//! drops the turn.
//!
//! There is no connect deadline here: the transport owns its connection, and
//! the default one, `transport::Reqwest::new`, gives a connection 30 s to
//! open. Nor is there a second idle deadline: rig's own idle timer is off.

use std::time::Duration;

use super::stream::READ_TIMEOUT;

/// Checked provider deadlines, passed by value without a shared mutable
/// setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timeouts {
    stream_idle: Duration,
}

impl Default for Timeouts {
    fn default() -> Self {
        Self::DEFAULT
    }
}

impl Timeouts {
    /// 300 s of stream silence.
    pub const DEFAULT: Self = Self {
        stream_idle: READ_TIMEOUT,
    };

    /// The same timeouts, a provider silent for `stream_idle` ending its turn.
    /// Any byte it sends counts, a keep-alive included, and a wait between two
    /// sends does not.
    #[must_use]
    pub const fn with_stream_idle(mut self, stream_idle: Duration) -> Self {
        self.stream_idle = stream_idle;
        self
    }

    /// Provider stream and socket inactivity limit.
    #[must_use]
    pub const fn stream_idle(self) -> Duration {
        self.stream_idle
    }
}
