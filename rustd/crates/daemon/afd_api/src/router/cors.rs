//! Browser Cross-Origin Resource Sharing (CORS) for tenant dashboard routes.
//!
//! Built on `tower_http::cors::CorsLayer` and mounted strictly on authenticated
//! browser-called tenant routes. Requests carrying `Origin` equal to the
//! configured dashboard origin (`[server] app_url`) receive matching CORS
//! headers without `Access-Control-Allow-Credentials` (authentication uses
//! `Authorization: Bearer`, never cookies). Foreign and originless responses
//! carry `Vary: Origin` with no `Access-Control-Allow-Origin`.

use std::time::Duration;

use http::{HeaderName, HeaderValue, Method, header};
use tower_http::cors::{AllowOrigin, CorsLayer};

/// Pre-flight cache lifetime: 24 hours (Firefox's documented ceiling; Chromium
/// clamps to 7200 s).
const PREFLIGHT_MAX_AGE: Duration = Duration::from_hours(24);

const IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static("idempotency-key");
const TRACEPARENT: HeaderName = HeaderName::from_static("traceparent");
const TRACESTATE: HeaderName = HeaderName::from_static("tracestate");
const SERVER_TIMING: HeaderName = HeaderName::from_static("server-timing");
const X_REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

/// Builds the tenant-route CORS layer for the deployment's dashboard origin.
pub(super) fn layer(origin: &str) -> CorsLayer {
    let allow_origin = HeaderValue::from_str(origin).map_or_else(
        |_| AllowOrigin::list(std::iter::empty::<HeaderValue>()),
        |value| AllowOrigin::list([value]),
    );
    CorsLayer::new()
        .allow_origin(allow_origin)
        .allow_methods([
            Method::GET,
            Method::POST,
            Method::PUT,
            Method::PATCH,
            Method::DELETE,
        ])
        .allow_headers([
            header::AUTHORIZATION,
            header::CONTENT_TYPE,
            header::IF_MATCH,
            header::IF_NONE_MATCH,
            IDEMPOTENCY_KEY,
            TRACEPARENT,
            TRACESTATE,
        ])
        .expose_headers([header::ETAG, SERVER_TIMING, X_REQUEST_ID])
        .max_age(PREFLIGHT_MAX_AGE)
}
