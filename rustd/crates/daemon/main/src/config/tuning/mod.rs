//! The daemon's numeric settings, one section per system.
//!
//! Each default is the value the code ran with before the setting existed.
//! Every count, size and timeout refuses zero; a pair whose order matters
//! refuses its wrong order.

mod runtime;

use std::time::Duration;

pub(crate) use runtime::{ApiTuning, RunnersTuning, TurnsTuning};

/// What the plane reads: every checked numeric section of the deployment file.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Tuning {
    pub server: ServerTimes,
    pub api: ApiTuning,
    pub runners: RunnersTuning,
    pub turns: TurnsTuning,
    pub save_ceilings: afd_fleet::run::save_ceilings::SaveCeilings,
    pub metrics: MetricTuning,
}

/// `[server]`'s request read timeout.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ServerTimes {
    /// How long a client gets to send a request's head, and then its body.
    pub read_timeout: Duration,
}

impl Default for ServerTimes {
    fn default() -> Self {
        Self::from(&super::settings::Server::default())
    }
}

impl From<&super::settings::Server> for ServerTimes {
    fn from(server: &super::settings::Server) -> Self {
        Self {
            read_timeout: super::settings::secs(server.read_timeout_seconds),
        }
    }
}

/// `[telemetry]`'s metric-table keys.
#[derive(Debug, Clone, Copy)]
pub(crate) struct MetricTuning {
    pub max_metric_series: usize,
}

impl Default for MetricTuning {
    fn default() -> Self {
        Self::from(&super::settings::Telemetry::default())
    }
}

impl From<&super::settings::Telemetry> for MetricTuning {
    fn from(telemetry: &super::settings::Telemetry) -> Self {
        Self {
            max_metric_series: telemetry.max_metric_series,
        }
    }
}

impl Default for Tuning {
    fn default() -> Self {
        Self::from(&super::settings::ConfigToml::default())
    }
}

impl From<&super::settings::ConfigToml> for Tuning {
    fn from(settings: &super::settings::ConfigToml) -> Self {
        Self {
            server: ServerTimes::from(&settings.server),
            api: ApiTuning::from(&settings.server),
            runners: RunnersTuning::from(&settings.runner),
            turns: settings.fleet.turns,
            save_ceilings: afd_fleet::run::save_ceilings::SaveCeilings::default(),
            metrics: MetricTuning::from(&settings.telemetry),
        }
    }
}

impl Tuning {
    /// The per-runner metric table's size.
    pub(crate) const fn metric_limits(&self) -> af_observability::producers::Limits {
        af_observability::producers::Limits {
            max_runner_series: self.metrics.max_metric_series,
        }
    }
}
