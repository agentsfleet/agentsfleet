//! Postgres rows for runner token and user subject lookups.

use af_core::id::Uuid7;
use afd_auth::directory::{Liveness, RunnerRecord};
use sqlx::FromRow;

/// `runner.runners`, with the reconciliation verdict riding the same read.
#[derive(Debug, FromRow)]
pub(super) struct RunnerTokenRow {
    pub(super) runner: Uuid7,
    pub(super) status: String,
    /// `degraded_reason IS NOT NULL`.
    pub(super) degraded: bool,
}

impl RunnerTokenRow {
    /// Live only when active; cordoned, draining and drained are paused, which
    /// an operator lifts. Any other status is refused as revoked.
    pub(super) fn into_record(self) -> RunnerRecord {
        use crate::sql::{
            RUNNER_STATUS_ACTIVE, RUNNER_STATUS_CORDONED, RUNNER_STATUS_DRAINED,
            RUNNER_STATUS_DRAINING,
        };
        let live = match self.status.as_str() {
            RUNNER_STATUS_ACTIVE => Liveness::Live,
            RUNNER_STATUS_CORDONED | RUNNER_STATUS_DRAINING | RUNNER_STATUS_DRAINED => {
                Liveness::Paused
            }
            _ => Liveness::Revoked,
        };
        RunnerRecord {
            runner: self.runner,
            degraded: self.degraded,
            live,
        }
    }
}

/// `identity.users.home_tenant_id` selected by `oidc_subject`.
#[derive(Debug, FromRow)]
pub(super) struct UserTenantRow {
    pub(super) home_tenant_id: Uuid7,
}
