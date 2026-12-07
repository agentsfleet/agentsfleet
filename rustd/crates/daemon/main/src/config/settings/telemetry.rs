//! `[telemetry]`: the log level, the exporter and the metric table's bounds.

use garde::Validate;
use serde::Deserialize;

use super::seconds;

#[derive(Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Telemetry {
    #[garde(skip)]
    pub otlp: af_otlp::PipelineSettings,
    #[garde(skip)]
    pub log_level: Option<LogLevel>,
    #[garde(inner(custom(|raw, &()| crate::config::urls::public(raw))))]
    pub posthog_host: Option<String>,
    #[garde(inner(custom(|raw, &()| crate::config::urls::public(raw))))]
    pub otlp_endpoint: Option<String>,
    #[garde(skip)]
    pub otlp_protocol: Option<String>,
    /// Distinct metric series kept; past this new ones are dropped.
    #[garde(range(min = 1))]
    pub max_metric_series: usize,
    /// A metric not updated within this is dropped.
    #[garde(range(min = 1))]
    pub metric_max_age_seconds: u32,
    /// Maximum model catalogue rows sampled into metrics gauges per export tick.
    #[garde(range(min = 1))]
    pub max_sampled_models: u32,
}

impl Default for Telemetry {
    fn default() -> Self {
        let metrics = af_observability::producers::Limits::default();
        Self {
            otlp: af_otlp::PipelineSettings::default(),
            log_level: None,
            posthog_host: None,
            otlp_endpoint: None,
            otlp_protocol: None,
            max_metric_series: metrics.max_runner_series,
            metric_max_age_seconds: seconds(metrics.model_snapshot_max_age),
            max_sampled_models: af_observability::producers::models::MAX_MODELS,
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
pub(in crate::config) enum LogLevel {
    Off,
    Error,
    Warn,
    Info,
    Debug,
    Trace,
}

impl std::fmt::Display for LogLevel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Off => "off",
            Self::Error => "error",
            Self::Warn => "warn",
            Self::Info => "info",
            Self::Debug => "debug",
            Self::Trace => "trace",
        })
    }
}
