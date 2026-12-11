//! Only deployment inputs accepted in the application file.

mod checkpoint;
mod database;
pub(crate) mod memory;
mod runner;
mod server;
mod services;
mod telemetry;

use garde::Validate;
use serde::Deserialize;

pub(super) use checkpoint::Checkpoint;
pub(super) use database::Database;
pub(crate) use memory::{HybridMemorySettings, Memory};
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
    #[garde(dive)]
    pub schedules: super::tuning::SchedulesTuning,
    #[garde(dive)]
    pub memory: Memory,
}

#[derive(Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(super) struct Outbound {
    /// Validated once, where `policies::read` turns it into the retry policy.
    #[garde(skip)]
    pub retries: afd_outbound::retry::RetrySettings,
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
