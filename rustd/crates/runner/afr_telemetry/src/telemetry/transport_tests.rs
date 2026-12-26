//! The production filter exports reviewed transport operations and rejects neighboring payload spans.

use super::Telemetry;
use af_core::env::MapEnv;
use af_observability::semconv::{RUNNER_SCOPE_NAME, SPAN_RUNNER_RUN};
use af_otlp::OTEL_ENDPOINT_KNOB;
use af_stream::Budget;
use af_wire::protocol::StreamKind;
use tracing::Instrument as _;
use tracing::instrument::WithSubscriber as _;
use tracing_subscriber::layer::SubscriberExt as _;

#[tokio::test]
async fn actual_frame_operations_reach_the_runner_exporter()
-> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let endpoint = crate::endpoint::Endpoint::from_env(&MapEnv::from_pairs([(
        OTEL_ENDPOINT_KNOB,
        "http://127.0.0.1:1",
    )]))?
    .ok_or("export endpoint missing")?;
    let telemetry = Telemetry::install(&endpoint)?;
    let subscriber = tracing_subscriber::registry().with(telemetry.layer());
    async {
        tracing::debug_span!(target: "af_stream::telemetry", "unreviewed_payload", payload = "fixture-private").in_scope(|| {});
        tracing::debug!(target: "af_stream::telemetry", event = "fixture_private_event");
        let stop = tokio_util::sync::CancellationToken::new();
        let frame = af_stream::encode(&"fixture-private", &Budget::default(), StreamKind::Reports, &stop, tokio::time::Instant::now() + std::time::Duration::from_secs(1)).await?;
        let (mut writer, reader) = tokio::io::duplex(64);
        drop(reader);
        assert!(af_stream::write(&mut writer, &frame, &stop, tokio::time::Instant::now() + std::time::Duration::from_secs(1)).await.is_err());
        Ok::<_, af_stream::Error>(())
    }.with_subscriber(subscriber).await?;
    telemetry.flush();
    assert_eq!(
        telemetry.exports().spans_lost().count(),
        2,
        "memory reservation and failed write reached the exporter; payload span and event stayed local"
    );
    Ok(())
}

// Value: protects=a long run's trace keeps its later model and tool calls;
// fails_when=the transport's memory waits are exported under a run, where each
// spends one of the second's spans, or are dropped from a connection's trace
// too; why_new=a six-minute run exported 168 spans of them; seam=the real
// frame encoder under the production layer.
#[tokio::test]
async fn a_run_spends_no_span_on_the_transports_memory_waits()
-> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    for (root, exported) in [(SPAN_RUNNER_RUN, 2), ("runner.connection", 3)] {
        let endpoint = crate::endpoint::Endpoint::from_env(&MapEnv::from_pairs([(
            OTEL_ENDPOINT_KNOB,
            "http://127.0.0.1:1",
        )]))?
        .ok_or("export endpoint missing")?;
        let telemetry = Telemetry::install(&endpoint)?;
        let subscriber = tracing_subscriber::registry().with(telemetry.layer());
        async {
            let root = if root == SPAN_RUNNER_RUN {
                tracing::info_span!(target: RUNNER_SCOPE_NAME, SPAN_RUNNER_RUN)
            } else {
                tracing::info_span!(target: RUNNER_SCOPE_NAME, "runner.connection")
            };
            async {
                let stop = tokio_util::sync::CancellationToken::new();
                let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(1);
                af_stream::encode(
                    &"frame",
                    &Budget::default(),
                    StreamKind::Reports,
                    &stop,
                    deadline,
                )
                .instrument(tracing::info_span!(target: RUNNER_SCOPE_NAME, "chat"))
                .await
                .map(drop)
            }
            .instrument(root)
            .await
        }
        .with_subscriber(subscriber)
        .await?;
        telemetry.flush();
        assert_eq!(
            telemetry.exports().spans_lost().count(),
            exported,
            "the root, its call, and only a connection's memory wait: {root}"
        );
    }
    Ok(())
}
