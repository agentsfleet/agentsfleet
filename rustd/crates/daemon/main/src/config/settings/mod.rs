//! Only deployment inputs accepted in the application file.

mod checkpoint;
mod database;
mod runner;
mod server;
mod services;
mod telemetry;

use garde::Validate;
use serde::Deserialize;

pub(super) use checkpoint::Checkpoint;
pub(super) use database::Database;
pub(super) use runner::{Listener, Runner};
pub(super) use server::Server;
pub(super) use services::{Connectors, Identity, Nats};
pub(super) use telemetry::Telemetry;

#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(super) struct ConfigToml {
    #[garde(dive)]
    pub outbound: Outbound,
    #[garde(dive)]
    pub fleet: Fleet,
    #[garde(dive)]
    pub server: Server,
    #[garde(dive)]
    pub database: Database,
    #[garde(dive)]
    pub runner: Runner,
    #[garde(dive)]
    pub nats: Nats,
    #[garde(dive)]
    pub identity: Identity,
    #[garde(dive)]
    pub connectors: Connectors,
    #[garde(dive)]
    pub telemetry: Telemetry,
    #[garde(dive)]
    pub checkpoint: Checkpoint,
    #[garde(dive)]
    pub api: super::tuning::ApiTuning,
    #[garde(dive)]
    pub runners: super::tuning::RunnersTuning,
    #[garde(dive)]
    pub turns: super::tuning::TurnsTuning,
    #[garde(dive)]
    pub context: super::tuning::ContextTuning,
    #[garde(dive)]
    pub billing: super::tuning::BillingTuning,
    #[garde(dive)]
    pub durable_tasks: super::tuning::DurableTasksTuning,
    #[garde(dive)]
    pub auth: super::tuning::AuthTuning,
    #[garde(dive)]
    pub credentials: super::tuning::CredentialsTuning,
}

#[derive(Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Outbound {
    /// Validated once, where `policies::read` turns it into the retry policy.
    #[garde(skip)]
    pub retries: afd_outbound::retry::RetrySettings,
    /// Maximum vendor calls in flight across all destination lanes.
    #[garde(range(min = 1))]
    pub max_in_flight_deliveries: usize,
    /// Maximum queued jobs per destination lane.
    #[garde(range(min = 1))]
    pub lane_depth: usize,
    /// Claim lease lifetime and renewal cadence.
    #[garde(dive)]
    pub claims: OutboundClaims,
}

impl Default for Outbound {
    fn default() -> Self {
        let limits = afd_outbound::OutboundLimits::default();
        Self {
            retries: afd_outbound::retry::RetrySettings::default(),
            max_in_flight_deliveries: limits.max_in_flight_deliveries,
            lane_depth: limits.lane_depth,
            claims: OutboundClaims::default(),
        }
    }
}

/// `[outbound.claims]`: delivery claim lease TTL and renewal cadence.
#[derive(Debug, Clone, Copy, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(super) struct OutboundClaims {
    /// Duration a delivery claim holds without renewal, in seconds.
    #[garde(range(min = 3))]
    pub ttl_seconds: u32,
    /// Renewal cadence while delivering; at most one third of `ttl_seconds`.
    #[garde(range(min = 1, max = self.ttl_seconds / 3))]
    pub renew_interval_seconds: u32,
}

impl Default for OutboundClaims {
    fn default() -> Self {
        let limits = afd_outbound::OutboundLimits::default();
        Self {
            ttl_seconds: seconds(limits.claim_ttl),
            renew_interval_seconds: seconds(limits.claim_renew),
        }
    }
}

#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Fleet {
    /// Validated once, where `policies::read` turns it into the policy.
    #[garde(skip)]
    pub durable_tasks: afd_fleet::durable_task::policy::DurableTaskSettings,
    /// `[fleet.create]`: a fleet create from its first message.
    #[garde(dive)]
    pub create: super::tuning::FleetCreateTuning,
}

/// Whole seconds of a compiled default, which are all far below `u32::MAX`.
fn seconds(duration: std::time::Duration) -> u32 {
    u32::try_from(duration.as_secs()).unwrap_or(u32::MAX)
}

pub(super) fn secs(value: u32) -> std::time::Duration {
    std::time::Duration::from_secs(u64::from(value))
}

pub(super) fn mins(value: u32) -> std::time::Duration {
    secs(value).saturating_mul(60)
}
