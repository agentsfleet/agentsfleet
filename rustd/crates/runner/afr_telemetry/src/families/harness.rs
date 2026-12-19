//! An exporter that records which label attributes each family's producer
//! wrote, over the runner census.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the runner"
)]

use std::collections::BTreeSet;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Duration;

use af_observability::metrics::instrument::Instruments;
use opentelemetry::metrics::MeterProvider as _;
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, Metric, MetricData, ResourceMetrics};
use opentelemetry_sdk::metrics::exporter::PushMetricExporter;
use opentelemetry_sdk::metrics::{PeriodicReader, SdkMeterProvider, Temporality};

use super::registry;

/// The instrumentation scope this suite records under.
const SCOPE: &str = "a-test";

/// One family as an export carried it, with its actual attribute pairs.
pub(super) type Attributes = BTreeSet<(String, String)>;
type Exported = (String, Attributes);

/// An exporter that hands back every family an export carried, with the label
/// attributes its producer actually wrote.
#[derive(Debug)]
struct Names(Sender<Exported>);

impl PushMetricExporter for Names {
    fn export(&self, metrics: &ResourceMetrics) -> impl Future<Output = OTelSdkResult> + Send {
        for scope in metrics.scope_metrics() {
            for metric in scope.metrics() {
                let _unread = self
                    .0
                    .send((metric.name().to_owned(), attributes_of(metric)));
            }
        }
        std::future::ready(Ok(()))
    }

    fn force_flush(&self) -> OTelSdkResult {
        Ok(())
    }

    fn shutdown_with_timeout(&self, _timeout: Duration) -> OTelSdkResult {
        Ok(())
    }

    fn temporality(&self) -> Temporality {
        Temporality::Cumulative
    }
}

/// The label attributes `metric`'s data points carry. The runner's families are
/// `f64` histograms and `u64` counters; any other shape carries none here.
fn attributes_of(metric: &Metric) -> Attributes {
    let keys: Vec<(String, String)> = match metric.data() {
        AggregatedMetrics::F64(MetricData::Histogram(histogram)) => histogram
            .data_points()
            .flat_map(|point| {
                point
                    .attributes()
                    .map(|pair| (pair.key.to_string(), pair.value.to_string()))
            })
            .collect(),
        AggregatedMetrics::U64(MetricData::Sum(sum)) => sum
            .data_points()
            .flat_map(|point| {
                point
                    .attributes()
                    .map(|pair| (pair.key.to_string(), pair.value.to_string()))
            })
            .collect(),
        _other_shape => Vec::new(),
    };
    keys.into_iter().collect()
}

/// An instrument set over the runner census, and the provider it records on.
pub(super) fn instruments() -> (Instruments, SdkMeterProvider, Receiver<Exported>) {
    let (sent, received) = mpsc::channel();
    let provider = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(Names(sent)).build())
        .build();
    let instruments = Instruments::new(
        registry().expect("the runner census reads"),
        provider.meter(SCOPE),
        provider.meter(SCOPE),
    );
    (instruments, provider, received)
}

#[test]
fn exporter_flushes_and_ignores_non_histogram_non_u64_shapes() {
    let (tx, rx) = mpsc::channel();
    let exporter = Names(tx);
    exporter.force_flush().expect("force_flush succeeds");
    drop(rx);

    let (_instruments, provider, exported) = instruments();
    provider
        .meter(SCOPE)
        .i64_gauge("test.other_shape")
        .build()
        .record(1, &[]);
    provider.force_flush().expect("provider flush succeeds");
    let rows: Vec<_> = exported.try_iter().collect();
    assert!(
        rows.iter()
            .any(|(name, attrs)| name == "test.other_shape" && attrs.is_empty())
    );
}
