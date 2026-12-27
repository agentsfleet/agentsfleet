//! The sections every run touches: list paging, runner assignment batching,
//! and turn backlog.

use garde::Validate;
use serde::Deserialize;

/// List reads (`[server]`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct ApiTuning {
    /// Rows a list returns when the caller names no size.
    pub default_page_size: u32,
    /// Most rows any list returns at once.
    pub max_page_size: u32,
}

impl Default for ApiTuning {
    fn default() -> Self {
        let pages = afd_http::paging::Pages::default();
        Self {
            default_page_size: pages.list.default_rows(),
            max_page_size: pages.list.max(),
        }
    }
}

/// Runner scheduling limits (`[runner.scheduling]`).
#[derive(Debug, Clone, Copy)]
pub(crate) struct RunnersTuning {
    /// Waiting turns considered per assignment pass.
    pub turns_per_assignment_pass: usize,
}

impl Default for RunnersTuning {
    fn default() -> Self {
        Self {
            turns_per_assignment_pass: afd_fleet::run::RunLimits::default().assign_batch_size,
        }
    }
}

/// Queued turns (`[fleet.turns]`).
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(crate) struct TurnsTuning {
    /// Queued turns across the deployment; past this new messages are refused.
    #[garde(range(min = 1))]
    pub max_queued_turns: u64,
}

impl Default for TurnsTuning {
    fn default() -> Self {
        Self {
            max_queued_turns: afd_turns::Budgets::default().deployment_backlog,
        }
    }
}
