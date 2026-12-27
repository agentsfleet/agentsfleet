//! Fleet creation timing settings.

use std::time::Duration;

/// How long a receipt answers its key when the deployment names nothing else.
///
/// Measured from the receipt's `created_at`: inside it the same key and body
/// replay the first result; at and past it the key is new and a claim of it
/// deletes the old receipt.
pub const DEFAULT_REPLAY_WINDOW: Duration = af_core::timing::DAY;

/// A fleet create's deployment settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FleetTuning {
    /// A repeated create within this returns the first answer.
    pub replay_window: Duration,
}

impl Default for FleetTuning {
    fn default() -> Self {
        Self {
            replay_window: DEFAULT_REPLAY_WINDOW,
        }
    }
}
