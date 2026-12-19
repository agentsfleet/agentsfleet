//! Retro-dating, epoch bounds, and segment timing for delivery spans.

use std::time::Duration;

use opentelemetry_sdk::trace::SpanData;

use super::{
    A_SECOND, attribute, delivery, every_segment, just_after_the_epoch, only_span, recorded,
    settled_at,
};
use crate::delivery::{Delivery, Segments};
use crate::semconv;

/// Every segment attribute on `span`, by key, rendered.
fn segment_attributes(span: &SpanData) -> Vec<(&'static str, Option<String>)> {
    [
        semconv::ATTR_DELIVERY_QUEUE_WAIT_MS,
        semconv::ATTR_DELIVERY_MEMORY_MS,
        semconv::ATTR_DELIVERY_MODEL_MS,
        semconv::ATTR_DELIVERY_TOOLS_MS,
        semconv::ATTR_DELIVERY_SANDBOX_WAIT_MS,
        semconv::ATTR_DELIVERY_SETTLE_MS,
        semconv::ATTR_DELIVERY_COMPLETE_MS,
    ]
    .into_iter()
    .map(|key| (key, attribute(span, key)))
    .collect()
}

/// The span is retro-dated: it ends when the report settled and starts a run
/// earlier.
#[test]
fn the_delivery_span_is_retro_dated_from_the_reported_duration() {
    let delivery = delivery();
    let completed_at = settled_at();
    let span = only_span(recorded(&delivery, completed_at));

    assert_eq!(span.end_time, completed_at, "the run ended when it settled");
    assert_eq!(
        span.start_time,
        completed_at - delivery.wall,
        "the start is the settle less the reported duration"
    );
    assert_eq!(
        span.end_time
            .duration_since(span.start_time)
            .expect("the span ends after it starts"),
        delivery.wall
    );
}

/// A duration that would start the run before the epoch records nothing.
#[test]
fn a_start_before_the_epoch_records_no_span() {
    let delivery = Delivery {
        wall: Duration::from_secs(60),
        ..delivery()
    };
    let spans = recorded(&delivery, just_after_the_epoch());

    assert!(
        spans.is_empty(),
        "an unplaceable start is skipped, not recorded at an invented time"
    );
}

/// With the event's creation known, the span is the whole round trip: it
/// starts when the event was created and ends when its completion published.
#[test]
fn the_delivery_span_starts_at_the_events_creation() {
    let completed_at = settled_at();
    let opened_at = completed_at - Duration::from_millis(900);
    let delivery = Delivery {
        opened_at: Some(opened_at),
        ..delivery()
    };
    let span = only_span(recorded(&delivery, completed_at));

    assert_eq!(
        (span.start_time, span.end_time),
        (opened_at, completed_at),
        "the round trip, not the runner's wall time"
    );
}

/// A creation instant the span cannot start at, after the end, falls back to
/// the reported duration.
#[test]
fn an_unplaceable_creation_falls_back_to_the_reported_duration() {
    let completed_at = settled_at();
    let delivery = Delivery {
        opened_at: Some(completed_at + A_SECOND),
        ..delivery()
    };
    let span = only_span(recorded(&delivery, completed_at));
    assert_eq!(
        (span.start_time, span.end_time),
        (completed_at - delivery.wall, completed_at)
    );
}

/// Each present segment is an attribute in whole milliseconds; an absent one
/// is no attribute at all, never zero.
#[test]
fn segments_are_exported_in_milliseconds_and_absent_ones_omitted() {
    let delivery = Delivery {
        segments: Segments {
            memory: None,
            sandbox_wait: None,
            ..every_segment()
        },
        ..delivery()
    };
    let span = only_span(recorded(&delivery, settled_at()));

    assert_eq!(
        segment_attributes(&span),
        vec![
            (semconv::ATTR_DELIVERY_QUEUE_WAIT_MS, Some("40".to_owned())),
            (semconv::ATTR_DELIVERY_MEMORY_MS, None),
            (semconv::ATTR_DELIVERY_MODEL_MS, Some("500".to_owned())),
            (semconv::ATTR_DELIVERY_TOOLS_MS, Some("0".to_owned())),
            (semconv::ATTR_DELIVERY_SANDBOX_WAIT_MS, None),
            (semconv::ATTR_DELIVERY_SETTLE_MS, Some("30".to_owned())),
            (semconv::ATTR_DELIVERY_COMPLETE_MS, Some("120".to_owned())),
        ]
    );
}
