//! The deployment ceiling: an estimate of unsettled turns across every
//! fleet, sampled on a cadence, refusing new work once it reaches the budget.
//! No per-fleet cap exists.

use af_core::error_code::{Coded as _, Logged};
use jiff::Timestamp;

use crate::Turns;

/// Deployment backlog ceiling checked against a sampled estimate.
pub const DEPLOYMENT_BACKLOG_BUDGET: u64 = 100_000;

const _: () = assert!(
    DEPLOYMENT_BACKLOG_BUDGET > 0,
    "a zero ceiling refuses every turn"
);

/// The ceiling one ledger admits under.
///
/// Plain numbers at the boundary rather than a `NonZero`, per the workspace's
/// reading of the guideline on type families; the compile-time assertion
/// above holds the default, and a suite that wants a small budget says so
/// through [`Turns::with_budgets`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budgets {
    /// Estimated unsettled turns across the deployment.
    pub deployment_backlog: u64,
    /// Sampling cadence for the deployment backlog estimate.
    pub sampling: BacklogSampling,
}

impl Default for Budgets {
    fn default() -> Self {
        Self {
            deployment_backlog: DEPLOYMENT_BACKLOG_BUDGET,
            sampling: BacklogSampling::default(),
        }
    }
}

impl Turns {
    /// Refresh when due; retain the previous soft estimate if sampling fails.
    pub(crate) async fn deployment_estimate(&self, now: Timestamp) -> u64 {
        let budget = self.budgets.deployment_backlog;
        let estimate = self.ceiling.estimate();
        if !self
            .ceiling
            .due(now, estimate, budget, self.budgets.sampling)
        {
            return estimate;
        }
        let claim = self.ceiling.claim();
        if !claim.won() {
            return estimate;
        }
        match self.backlog().await {
            Ok(read) => {
                claim.publish(read.rows, now);
                self.ceiling.estimate()
            }
            Err(unread) => {
                let Logged { error_code, reason } = unread.logged();
                tracing::debug!(error_code, reason, event = "turn_ceiling_unread",);
                estimate
            }
        }
    }
}

mod ceiling;

pub(crate) use self::ceiling::Ceiling;
pub use self::ceiling::{BacklogSampling, REFUSING_INTERVAL, SAMPLE_EVERY, SAMPLE_INTERVAL};
