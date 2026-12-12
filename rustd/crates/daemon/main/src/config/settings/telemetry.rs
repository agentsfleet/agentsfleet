//! `[telemetry]`: the log level, OTLP exporter pipeline, and metric table bounds.

use garde::Validate;
use serde::Deserialize;

#[derive(Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub(in crate::config) struct Telemetry {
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
    /// Seconds between metric collection and export.
    #[garde(skip)]
    pub metrics_export_interval_seconds: u64,
    /// Maximum wait before exporting a partial span batch.
    #[garde(skip)]
    pub trace_export_interval_seconds: u64,
    /// Maximum wait before exporting a partial log batch.
    #[garde(skip)]
    pub log_export_interval_seconds: u64,
    /// Optional file override for each export request's timeout.
    #[garde(skip)]
    pub export_timeout_seconds: Option<u64>,
    /// Maximum queued spans across this process.
    #[garde(skip)]
    pub trace_queue_capacity: usize,
    /// Maximum spans in one export batch.
    #[garde(skip)]
    pub trace_batch_size: usize,
    /// Maximum queued log records across this process.
    #[garde(skip)]
    pub log_queue_capacity: usize,
    /// Maximum log records in one export batch.
    #[garde(skip)]
    pub log_batch_size: usize,
}

impl Telemetry {
    pub(in crate::config) fn pipeline_settings(&self) -> af_otlp::PipelineSettings {
        af_otlp::PipelineSettings {
            metrics_export_interval_seconds: self.metrics_export_interval_seconds,
            trace_export_interval_seconds: self.trace_export_interval_seconds,
            log_export_interval_seconds: self.log_export_interval_seconds,
            export_timeout_seconds: self.export_timeout_seconds,
            trace_queue_capacity: self.trace_queue_capacity,
            trace_batch_size: self.trace_batch_size,
            log_queue_capacity: self.log_queue_capacity,
            log_batch_size: self.log_batch_size,
        }
    }
}

impl Default for Telemetry {
    fn default() -> Self {
        let metrics = af_observability::producers::Limits::default();
        let otlp = af_otlp::PipelineSettings::default();
        Self {
            log_level: None,
            posthog_host: None,
            otlp_endpoint: None,
            otlp_protocol: None,
            max_metric_series: metrics.max_runner_series,
            metrics_export_interval_seconds: otlp.metrics_export_interval_seconds,
            trace_export_interval_seconds: otlp.trace_export_interval_seconds,
            log_export_interval_seconds: otlp.log_export_interval_seconds,
            export_timeout_seconds: otlp.export_timeout_seconds,
            trace_queue_capacity: otlp.trace_queue_capacity,
            trace_batch_size: otlp.trace_batch_size,
            log_queue_capacity: otlp.log_queue_capacity,
            log_batch_size: otlp.log_batch_size,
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
