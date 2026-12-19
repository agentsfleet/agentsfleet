//! The delivery span says what happened, and when it happened.

#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

mod timing;

use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use opentelemetry::trace::{SpanId, TracerProvider as _};
use opentelemetry_sdk::error::OTelSdkResult;
use opentelemetry_sdk::trace::{SdkTracerProvider, SpanData, SpanExporter};

use super::{Delivery, Segments};
use crate::semconv;

/// A collector that keeps what it is handed.
#[derive(Debug, Default, Clone)]
struct Collected(Arc<Mutex<Vec<SpanData>>>);

impl Collected {
    /// Every span exported so far.
    fn spans(&self) -> Vec<SpanData> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl SpanExporter for Collected {
    fn export(&self, batch: Vec<SpanData>) -> impl Future<Output = OTelSdkResult> + Send {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend(batch);
        std::future::ready(Ok(()))
    }
}

/// How far past the epoch a report settles, in these tests.
///
/// Far enough that a run of any length still starts after the epoch, so a test
/// about durations is never accidentally a test about the epoch — which is
/// what [`just_after_the_epoch`] is for instead.
const SETTLED_AT_SECONDS: u64 = 1_700_000_000;

/// One second, as the whole distance between the epoch and a settle no run
/// can fit before.
const A_SECOND: Duration = Duration::from_secs(1);

/// When a report settles, in these tests.
fn settled_at() -> SystemTime {
    SystemTime::UNIX_EPOCH + Duration::from_secs(SETTLED_AT_SECONDS)
}

/// A settle instant no run can fit before.
fn just_after_the_epoch() -> SystemTime {
    SystemTime::UNIX_EPOCH + A_SECOND
}

/// One settled run, with every field distinguishable from every other.
fn delivery() -> Delivery<'static> {
    Delivery {
        tenant_id: "01936f00-0000-7000-8000-000000007e11",
        workspace_id: "01936f00-0000-7000-8000-000000005402",
        fleet_id: "01936f00-0000-7000-8000-0000000f1ee7",
        turn_id: "01936f00-0000-7000-8000-00000000e7e1",
        posture: "self_managed",
        provider: "Anthropic",
        model: "claude-fable-5-1",
        input_tokens: 4_096,
        output_tokens: 512,
        wall: Duration::from_secs(90),
        opened_at: None,
        segments: every_segment(),
    }
}

/// Every segment present, each a distinct number of milliseconds.
const fn every_segment() -> Segments {
    Segments {
        queue_wait: Some(Duration::from_millis(40)),
        memory: Some(Duration::from_millis(85)),
        model: Some(Duration::from_millis(500)),
        tools: Some(Duration::from_millis(0)),
        sandbox_wait: Some(Duration::from_millis(12)),
        settle: Some(Duration::from_millis(30)),
        complete: Some(Duration::from_millis(120)),
    }
}

/// Records `delivery` through a real provider and answers what was exported.
fn recorded(delivery: &Delivery<'_>, completed_at: SystemTime) -> Vec<SpanData> {
    let collector = Collected::default();
    let provider = SdkTracerProvider::builder()
        .with_simple_exporter(collector.clone())
        .build();
    delivery.record_on(&provider.tracer(semconv::SCOPE_NAME), completed_at);
    let _flushed = provider.force_flush();
    collector.spans()
}

/// The one span a delivery produces.
fn only_span(spans: Vec<SpanData>) -> SpanData {
    let mut spans = spans;
    assert_eq!(spans.len(), 1, "one delivery is one span");
    spans.pop().expect("the length was just asserted")
}

/// The value of `key` on `span`, rendered.
fn attribute(span: &SpanData, key: &str) -> Option<String> {
    span.attributes
        .iter()
        .find(|attribute| attribute.key.as_str() == key)
        .map(|attribute| attribute.value.to_string())
}

/// The span carries exactly the declared attributes, and each says its fact.
#[test]
fn the_delivery_span_carries_every_declared_key() {
    let delivery = delivery();
    let span = only_span(recorded(&delivery, settled_at()));

    assert_eq!(span.name, semconv::SPAN_FLEET_DELIVERY);
    for key in semconv::DELIVERY_SPAN_KEYS {
        assert!(
            attribute(&span, key).is_some(),
            "the span declares `{key}` and did not carry it"
        );
    }
    for carried in &span.attributes {
        assert!(
            semconv::DELIVERY_SPAN_KEYS.contains(&carried.key.as_str()),
            "the span carried `{}`, which nothing declares",
            carried.key
        );
    }

    assert_eq!(
        attribute(&span, semconv::ATTR_OPERATION_NAME).as_deref(),
        Some(semconv::OPERATION_INVOKE_AGENT)
    );
    assert_eq!(
        attribute(&span, semconv::ATTR_AGENT_ID).as_deref(),
        Some(delivery.fleet_id),
        "the fleet IS the agent identity in this product"
    );
    assert_eq!(
        attribute(&span, semconv::ATTR_PROVIDER_NAME).as_deref(),
        Some("anthropic"),
        "the configured spelling is normalised to the well-known one"
    );
    assert_eq!(
        attribute(&span, semconv::ATTR_USAGE_INPUT_TOKENS).as_deref(),
        Some("4096")
    );
    assert_eq!(
        attribute(&span, semconv::ATTR_TENANT_ID).as_deref(),
        Some(delivery.tenant_id)
    );
}

/// The span is a root, never a child of the request that delivered it.
#[test]
fn the_delivery_span_is_a_root() {
    let span = only_span(recorded(&delivery(), settled_at()));

    assert_eq!(
        span.parent_span_id,
        SpanId::INVALID,
        "a delivery span has no parent — see the module note"
    );
}

/// A private provider stays unnamed, and the rest of the span still lands.
#[test]
fn an_unmapped_provider_is_omitted_rather_than_exported() {
    let delivery = Delivery {
        provider: "our-internal-gateway",
        ..delivery()
    };
    let span = only_span(recorded(&delivery, settled_at()));

    assert_eq!(
        attribute(&span, semconv::ATTR_PROVIDER_NAME),
        None,
        "arbitrary private names are outside the compiled public provider set"
    );
    assert_eq!(
        attribute(&span, semconv::ATTR_REQUEST_MODEL).as_deref(),
        Some(delivery.model),
        "the omission costs one attribute, not the span"
    );
}

#[test]
fn hosted_models_keep_the_serving_provider_separate_from_the_model() {
    for (configured, provider) in [
        ("Fireworks", "fireworks"),
        ("openrouter", "openrouter"),
        ("minimax", "minimax"),
        ("gemini", "gcp.gemini"),
    ] {
        let delivery = Delivery {
            provider: configured,
            model: "accounts/fireworks/models/minimax-m3p1-flash",
            ..delivery()
        };
        let span = only_span(recorded(&delivery, settled_at()));
        assert_eq!(
            attribute(&span, semconv::ATTR_PROVIDER_NAME).as_deref(),
            Some(provider)
        );
        assert_eq!(
            attribute(&span, semconv::ATTR_REQUEST_MODEL).as_deref(),
            Some("accounts/fireworks/models/minimax-m3p1-flash")
        );
    }
}

/// Every attribute carries the field it is named for.
#[test]
fn every_attribute_carries_the_field_it_is_named_for() {
    let delivery = delivery();
    let span = only_span(recorded(&delivery, settled_at()));

    for (key, expected) in [
        (semconv::ATTR_USAGE_OUTPUT_TOKENS, "512"),
        (semconv::ATTR_EXECUTION_POSTURE, delivery.posture),
        (semconv::ATTR_WORKSPACE_ID, delivery.workspace_id),
        (semconv::ATTR_TURN_ID, delivery.turn_id),
        (semconv::ATTR_REQUEST_MODEL, delivery.model),
    ] {
        assert_eq!(
            attribute(&span, key).as_deref(),
            Some(expected),
            "`{key}` carried something other than the field it names"
        );
    }
}

/// A count past the signed range saturates rather than wrapping.
#[test]
fn a_count_past_the_signed_range_saturates_rather_than_wrapping() {
    let delivery = Delivery {
        input_tokens: u64::MAX,
        ..delivery()
    };
    let span = only_span(recorded(&delivery, settled_at()));

    assert_eq!(
        attribute(&span, semconv::ATTR_USAGE_INPUT_TOKENS).as_deref(),
        Some(i64::MAX.to_string().as_str()),
        "an absurd count is capped at the largest attribute value, never wrapped"
    );
}
