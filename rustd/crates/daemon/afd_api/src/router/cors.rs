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
// not a limit: a browser asks again after it
const PREFLIGHT_MAX_AGE: Duration = Duration::from_hours(24);

const IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static("idempotency-key");
const TRACEPARENT: HeaderName = HeaderName::from_static("traceparent");
const TRACESTATE: HeaderName = HeaderName::from_static("tracestate");
const SERVER_TIMING: HeaderName = HeaderName::from_static("server-timing");
const X_REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

/// Builds the browser-CORS layer for the deployment's configured dashboard origin.
pub(super) fn layer(origin: &str) -> CorsLayer {
    let allow_origin = HeaderValue::from_str(origin).map_or_else(
        |_| {
            let (event, message) = (
                &"cors_origin_invalid",
                format_args!(
                    "configured dashboard origin is not a valid HTTP header value; CORS closed"
                ),
            );
            tracing::warn!(message, event);
            AllowOrigin::list(std::iter::empty::<HeaderValue>())
        },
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
        .expose_headers([
            header::ETAG,
            header::RETRY_AFTER,
            SERVER_TIMING,
            X_REQUEST_ID,
        ])
        .max_age(PREFLIGHT_MAX_AGE)
}

#[cfg(test)]
mod tests {
    use axum::{Router, body::Body, routing::get};
    use http::{Request, StatusCode, header};
    use tower::ServiceExt as _;

    #[tokio::test]
    async fn invalid_origin_fails_closed_without_allowing_any_origin() {
        let capture = af_core::test_util::trace::Capture::install();
        let app = Router::new()
            .route("/ping", get(async || StatusCode::OK))
            .layer(super::layer("https://bad\r\norigin.example"));
        let req = Request::builder()
            .uri("/ping")
            .header(header::ORIGIN, "https://app.example")
            .body(Body::empty())
            .ok();
        let resp = app.oneshot(req.unwrap_or_default()).await.ok();
        let headers = resp.map_or_default(|r| r.headers().clone());
        assert!(headers.get(header::ACCESS_CONTROL_ALLOW_ORIGIN).is_none());
        assert!(headers.get(header::VARY).is_some());
        assert!(
            capture
                .events()
                .iter()
                .any(|e| e.field("event") == Some("cors_origin_invalid"))
        );
    }
}
