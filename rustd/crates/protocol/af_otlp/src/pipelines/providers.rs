//! The three signal providers [`super::Builder::install`] assembles: each
//! one an OTLP/HTTP exporter wrapped in its counting layer, then the SDK
//! provider over it.
//!
//! Split from the module root along the line between configuring a process's
//! telemetry and building one signal's pipeline. The path append the root's
//! note insists on happens here, through `OtlpConfig::signal_endpoint`.

use std::collections::HashMap;
use std::time::Duration;

use af_observability::metrics::export::{BatchDrops, CountingMetricExporter};
use af_observability::metrics::instrument::series_ceilings;
use af_observability::metrics::registry::Registry;
use af_observability::{CountingExporter, CountingLogExporter, LogDrops, SpanDrops};
use opentelemetry_otlp::{WithExportConfig as _, WithHttpConfig as _};
use opentelemetry_sdk::Resource;
use opentelemetry_sdk::logs::{
    BatchConfigBuilder as LogBatchConfigBuilder, BatchLogProcessor, SdkLoggerProvider,
};
use opentelemetry_sdk::metrics::{PeriodicReader, SdkMeterProvider, Temporality};
use opentelemetry_sdk::trace::{
    BatchConfigBuilder, BatchSpanProcessor, SdkTracerProvider, ShouldSample,
};

use super::{LOGS_PATH, METRICS_PATH, TRACES_PATH};
use crate::config::OtlpConfig;
use crate::error::Result;

/// The span pipeline: the counting exporter behind one batch processor sized
/// by the pinned constants, and the sampler the binary added.
pub(super) fn tracer(
    config: &OtlpConfig,
    resource: &Resource,
    headers: &HashMap<String, String>,
    sampler: Option<Box<dyn ShouldSample>>,
) -> Result<(SdkTracerProvider, SpanDrops)> {
    let spans = CountingExporter::new(
        opentelemetry_otlp::SpanExporter::builder()
            .with_http()
            .with_endpoint(config.signal_endpoint(TRACES_PATH))
            .with_protocol(config.encoding().wire())
            .with_timeout(config.timeout())
            .with_headers(headers.clone())
            .build()?,
    );
    let spans_lost = spans.drops();
    let batch = BatchSpanProcessor::builder(spans)
        .with_batch_config(
            BatchConfigBuilder::default()
                .with_max_queue_size(config.pipeline().trace_queue_capacity)
                .with_max_export_batch_size(config.pipeline().trace_batch_size)
                .with_scheduled_delay(Duration::from_secs(
                    config.pipeline().trace_export_interval_seconds,
                ))
                .build(),
        )
        .build();
    let mut builder = SdkTracerProvider::builder()
        .with_resource(resource.clone())
        .with_span_processor(batch);
    if let Some(sampler) = sampler {
        builder = builder.with_sampler(sampler);
    }
    Ok((builder.build(), spans_lost))
}

/// The log pipeline, where the binary asked for one. Counted like the other
/// two signals; the wrapper does not warn, and `CountingLogExporter` says
/// why.
pub(super) fn logger(
    config: &OtlpConfig,
    resource: &Resource,
    headers: &HashMap<String, String>,
    wanted: bool,
) -> Result<(Option<SdkLoggerProvider>, LogDrops)> {
    if !wanted {
        return Ok((None, LogDrops::new()));
    }
    let logs = CountingLogExporter::new(
        opentelemetry_otlp::LogExporter::builder()
            .with_http()
            .with_endpoint(config.signal_endpoint(LOGS_PATH))
            .with_protocol(config.encoding().wire())
            .with_timeout(config.timeout())
            .with_headers(headers.clone())
            .build()?,
    );
    let records_lost = logs.drops();
    let logger = SdkLoggerProvider::builder()
        .with_resource(resource.clone())
        .with_log_processor(
            BatchLogProcessor::builder(logs)
                .with_batch_config(
                    LogBatchConfigBuilder::default()
                        .with_max_queue_size(config.pipeline().log_queue_capacity)
                        .with_max_export_batch_size(config.pipeline().log_batch_size)
                        .with_scheduled_delay(Duration::from_secs(
                            config.pipeline().log_export_interval_seconds,
                        ))
                        .build(),
                )
                .build(),
        )
        .build();
    Ok((Some(logger), records_lost))
}

/// The meter provider. It sends running totals, so a lost batch heals with the
/// next one and any collector can forward them unchanged.
pub(super) fn meter_provider(
    config: &OtlpConfig,
    resource: &Resource,
    registry: &Registry,
    headers: &HashMap<String, String>,
) -> Result<(SdkMeterProvider, BatchDrops)> {
    let exporter = CountingMetricExporter::new(
        opentelemetry_otlp::MetricExporter::builder()
            .with_http()
            .with_endpoint(config.signal_endpoint(METRICS_PATH))
            .with_protocol(config.encoding().wire())
            .with_timeout(config.timeout())
            .with_headers(headers.clone())
            .with_temporality(Temporality::Cumulative)
            .build()?,
    );
    let cycles_lost = exporter.drops();
    let provider = SdkMeterProvider::builder()
        .with_resource(resource.clone())
        .with_reader(
            PeriodicReader::builder(exporter)
                .with_interval(Duration::from_secs(
                    config.pipeline().metrics_export_interval_seconds,
                ))
                .build(),
        )
        .with_view(series_ceilings(registry)?)
        .build();
    Ok((provider, cycles_lost))
}
