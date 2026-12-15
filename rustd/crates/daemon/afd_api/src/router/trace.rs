//! One server span per matched request, carrying the template and nothing else.
//!
//! # The whole point is what is absent
//!
//! The raw path is deliberately not carried into the span: it holds real
//! workspace, fleet, and run identifiers. The matched route's template is.
//! Both halves matter, and for different reasons.
//!
//! Privacy: a concrete path is tenant data, and a span attribute is exported to
//! a third-party backend. Cardinality: a route dimension with one value per
//! request is not a dimension — it cannot be grouped, and it prices like a log.
//!
//! # Why the template comes from axum and not from the route table
//!
//! [`MatchedPath`] hands back the exact string the router was mounted with, and
//! the router is mounted from [`crate::route::Route`]'s own templates. So it IS
//! the table's template — read back from the place that matched it, rather than
//! looked up a second time by a key that could disagree.
//!
//! # Why an unmatched request gets no span
//!
//! This is a `route_layer`, so it runs only when a route matched. A 404 has no
//! template by definition, and the alternatives are both worse: a span with the
//! raw path is the leak this module exists to prevent, and a span with a
//! constant placeholder buys a dimension where every unmatched request looks
//! like every other.

use std::time::Instant;

use af_observability::semconv;
use axum::extract::{MatchedPath, Request};
use axum::middleware::Next;
use axum::response::Response;
use http::{HeaderMap, HeaderName, HeaderValue};
use opentelemetry::propagation::{Extractor, TextMapPropagator as _};
use opentelemetry::trace::TraceContextExt as _;
use opentelemetry_sdk::propagation::TraceContextPropagator;
use tracing::Instrument as _;
use tracing_opentelemetry::OpenTelemetrySpanExt as _;

/// The template for a request that matched nothing.
///
/// Unreachable through the router, which mounts this as a `route_layer`. It
/// exists so reading the extension is total, and it is a constant rather than
/// the raw path so that even the unreachable arm cannot leak one.
const UNMATCHED: &str = "unmatched";

/// Standard W3C `Server-Timing` header exposing daemon processing duration.
const SERVER_TIMING: HeaderName = HeaderName::from_static("server-timing");

struct HeaderExtractor<'a>(&'a HeaderMap);

impl Extractor for HeaderExtractor<'_> {
    fn get(&self, key: &str) -> Option<&str> {
        let value = self.0.get(key)?;
        value.to_str().ok()
    }

    fn keys(&self) -> Vec<&str> {
        self.0.keys().map(HeaderName::as_str).collect()
    }
}

/// Wraps one matched request in a server span, linking any valid incoming W3C
/// `traceparent` parent context and appending `Server-Timing: afd;dur=<ms>`.
pub async fn record(request: Request, next: Next) -> Response {
    // Read before the request is moved. `MatchedPath` is present because this
    // layer only runs on a matched route; the fallback keeps the read total
    // rather than describing a state the mounting makes unreachable.
    let template = request
        .extensions()
        .get::<MatchedPath>()
        .map_or(UNMATCHED, MatchedPath::as_str)
        .to_owned();
    let method = request.method().to_string();
    let started = Instant::now();
    let mut observed = af_observability::producers::http::Request::begin(&template, &method);
    let span = open_request_span(&template, &method, request.headers());

    // `Instrument` rather than an entered guard: the inner future crosses await
    // points, and a guard held across one attributes another task's work to
    // this span.
    let mut response = next.run(request).instrument(span.clone()).await;

    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    append_server_timing(response.headers_mut(), &format!("afd;dur={elapsed_ms:.1}"));
    observed.response(response.status().as_u16());
    span.record(
        semconv::ATTR_HTTP_RESPONSE_STATUS_CODE,
        response.status().as_u16(),
    );
    response
}

fn append_server_timing(headers: &mut HeaderMap, value: &str) {
    if let Ok(timing) = HeaderValue::from_str(value) {
        headers.append(SERVER_TIMING, timing);
    }
}

/// Opens `http.server.request` with valid incoming W3C `traceparent` attached
/// synchronously so `OpenTelemetryLayer::on_new_span` links even inside
/// `tracing_subscriber::reload::Layer` while keeping the request future `Send`.
fn open_request_span(template: &str, method: &str, headers: &HeaderMap) -> tracing::Span {
    let parent_cx = TraceContextPropagator::new().extract(&HeaderExtractor(headers));
    let has_valid_parent = parent_cx.span().span_context().is_valid();
    let span = {
        let _otel_parent = has_valid_parent.then(|| parent_cx.clone().attach());
        tracing::info_span!(
            "http.server.request",
            "http.route" = template,
            "http.request.method" = method,
            // Declared empty and filled once the handler answers, so the field
            // belongs to the span from the moment it opens rather than appearing
            // on it late.
            "http.response.status_code" = tracing::field::Empty,
        )
    };
    if has_valid_parent {
        let _attached = span.set_parent(parent_cx);
    }
    span
}

#[cfg(test)]
mod tests {
    use http::{HeaderMap, HeaderValue};
    use opentelemetry::propagation::Extractor as _;

    use super::{HeaderExtractor, SERVER_TIMING, append_server_timing};

    #[test]
    fn header_extractor_exposes_keys_and_values() {
        let mut headers = HeaderMap::new();
        headers.insert(
            "traceparent",
            HeaderValue::from_static("00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01"),
        );
        let extractor = HeaderExtractor(&headers);
        assert_eq!(extractor.keys(), vec!["traceparent"]);
        assert!(extractor.get("traceparent").is_some());
    }

    #[test]
    fn append_server_timing_ignores_invalid_header_values() {
        let mut headers = HeaderMap::new();
        append_server_timing(&mut headers, "afd;dur=1.5");
        assert_eq!(
            headers.get(SERVER_TIMING).and_then(|v| v.to_str().ok()),
            Some("afd;dur=1.5")
        );
        let mut bad = HeaderMap::new();
        append_server_timing(&mut bad, "afd;dur=\n");
        assert!(bad.get(SERVER_TIMING).is_none());
    }
}
