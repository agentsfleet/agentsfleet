//! Browser Cross-Origin Resource Sharing (CORS) for the configured dashboard origin.
//!
//! Only requests carrying an `Origin` header equal to the deployment's configured
//! dashboard origin (`[server] app_url`) receive `Access-Control-Allow-Origin` and
//! `Access-Control-Allow-Credentials: true`. CLI, runner, and server-to-server
//! requests omit `Origin` and pass through untouched.

use axum::extract::{Request, State};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use http::{HeaderValue, Method, StatusCode, header};

/// Pre-flight cache lifetime: 24 hours (Firefox's documented ceiling; Chromium
/// clamps to 7200 s).
const PREFLIGHT_MAX_AGE: &str = "86400";

/// Allowed HTTP methods for browser-initiated API calls.
const ALLOW_METHODS: &str = "GET, POST, PUT, PATCH, DELETE, OPTIONS";

/// Allowed request headers for authenticated Clerk and traced browser API calls.
const ALLOW_HEADERS: &str = "authorization, content-type, if-match, traceparent, tracestate";

/// Response headers readable by browser fetch instrumentation and `ETag` caches.
const EXPOSE_HEADERS: &str = "etag, server-timing, x-request-id";

/// Configured browser origin permitted to issue credentialed API requests.
#[derive(Debug, Clone)]
pub(super) struct AllowedOrigin(Option<HeaderValue>);

impl AllowedOrigin {
    /// Builds the allowed origin header from the validated `Dashboard` origin.
    pub(super) fn new(origin: &str) -> Self {
        Self(HeaderValue::from_str(origin).ok())
    }
}

/// Handles `OPTIONS` preflight requests for the dashboard origin and decorates
/// matching browser responses with CORS headers.
pub(super) async fn layer(
    State(allowed): State<AllowedOrigin>,
    request: Request,
    next: Next,
) -> Response {
    let Some(allowed_value) = allowed.0.filter(|value| {
        request
            .headers()
            .get(header::ORIGIN)
            .is_some_and(|origin| origin.as_bytes() == value.as_bytes())
    }) else {
        return next.run(request).await;
    };
    if request.method() == Method::OPTIONS
        && request
            .headers()
            .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD)
    {
        let mut response = StatusCode::NO_CONTENT.into_response();
        let headers = response.headers_mut();
        headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, allowed_value);
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
            HeaderValue::from_static("true"),
        );
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static(ALLOW_METHODS),
        );
        headers.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static(ALLOW_HEADERS),
        );
        headers.insert(
            header::ACCESS_CONTROL_MAX_AGE,
            HeaderValue::from_static(PREFLIGHT_MAX_AGE),
        );
        headers.append(header::VARY, HeaderValue::from_static("Origin"));
        return response;
    }
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, allowed_value);
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
        HeaderValue::from_static("true"),
    );
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static(EXPOSE_HEADERS),
    );
    headers.append(header::VARY, HeaderValue::from_static("Origin"));
    response
}
