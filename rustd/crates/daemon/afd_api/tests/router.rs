//! The router: what it serves, what it refuses, and what it does not claim.
//!
//! The assertion that matters most here is a NEGATIVE one. axum answers HEAD
//! with the GET handler unless something stops it, and the scope table
//! resolves an unnamed method to the WRITE rung — so a HEAD that reached the
//! router would be answered by a read handler behind a write gate. axum makes
//! that live by default, which is why the router refuses HEAD outright.
//!
//! What the two probes report is `router_probes.rs`, which sends through the
//! helper here.
#![cfg(feature = "test-util")]

use crate::harness;

use afd_api::router::ReadyInputs;
use afd_http::route::Route;
use axum::response::Response;
use http::{Method, StatusCode};

use self::harness::Fleet;

/// Sends one request at a router whose dependencies report `inputs`.
///
/// No credential, deliberately. Every assertion in this suite is about ROUTING
/// — which paths exist, which methods they answer, and what an unmounted one
/// does — and a guarded route answers those questions from its refusal exactly
/// as well as from its handler. The credential matrix is `runner_plane/mod.rs`.
pub(crate) async fn send(method: Method, path: &str, inputs: ReadyInputs) -> Response {
    let router = Fleet::new().reporting(inputs).router();
    harness::send(&router, method, path, None, "").await
}

/// Every dependency reachable.
pub(crate) const ALL_HEALTHY: ReadyInputs = ReadyInputs {
    database: true,
    queue: true,
};

/// HEAD is refused, not answered by the GET handler behind it.
#[tokio::test]
async fn test_head_is_refused_on_a_route_that_serves_get() {
    let refused = send(Method::HEAD, "/healthz", ALL_HEALTHY).await;

    assert_eq!(
        refused.status(),
        StatusCode::METHOD_NOT_ALLOWED,
        "axum answers HEAD from the GET handler unless the router stops it"
    );
}

/// Every tabled template with no path parameter resolves through the full
/// router.
///
/// Not a 200: a mounted route answers its guard's refusal, or a 405 when it
/// serves a method other than the GET sent here. What is asserted is that the
/// PATH resolves through the layered router, which `route_verbs.rs` cannot see
/// because it probes each route's unlayered mount. A parameterised template is
/// skipped because it would have to be filled in to be requested at all.
#[tokio::test]
async fn test_every_parameterless_template_resolves() {
    for route in Route::all() {
        let template = route.meta().template;
        if template.contains('{') {
            continue;
        }
        let response = send(Method::GET, template, ALL_HEALTHY).await;
        assert_ne!(
            response.status(),
            StatusCode::NOT_FOUND,
            "{template} is tabled, so the router must serve it"
        );
    }
}

/// The connect completion's path has no open door.
///
/// It redeems an authorization code and writes a connection, so the bearer
/// guard covers the whole path: an unproven caller is turned away before any
/// method is matched, whichever method it sends.
#[tokio::test]
async fn test_the_connect_completion_path_is_bearer_guarded_for_every_method() {
    const PATH: &str = "/v1/connectors/github/callback";

    for method in [Method::POST, Method::GET] {
        let unproven = send(method.clone(), PATH, ALL_HEALTHY).await;
        assert_eq!(unproven.status(), StatusCode::UNAUTHORIZED, "{method}");
    }
}

/// The ownership layer over a router assembled by hand: a route whose path
/// carries no workspace, and one whose guard was never mounted. Both are
/// this daemon's wiring mistake, so both fail closed as internal faults
/// rather than as a caller's missing or foreign workspace.
#[tokio::test]
async fn an_ownership_layer_mounted_by_hand_fails_closed() {
    use afd_http::auth::{Owner, own};
    use afd_http::route::{Guard, RouteClass, RouteMeta, Scopes};
    use std::sync::Arc;

    const TEMPLATE: &str = "/v1/workspaces/{workspace_id}/probe";
    let owner = Owner::new(
        Arc::new(Fleet::new()),
        RouteMeta::new(
            Guard::Bearer,
            RouteClass::Api,
            TEMPLATE,
            Scopes::Always(&[]),
        ),
    );
    let router = axum::Router::new()
        .route("/probe", axum::routing::get(async || "served"))
        .route(TEMPLATE, axum::routing::get(async || "served"))
        .layer(axum::middleware::from_fn_with_state(owner, own::<Fleet>));

    for path in [
        "/probe",
        "/v1/workspaces/0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d02/probe",
    ] {
        let response = harness::send(&router, Method::GET, path, None, "").await;
        assert_eq!(
            response.status(),
            StatusCode::INTERNAL_SERVER_ERROR,
            "{path}"
        );
        assert_eq!(
            harness::code_of(response).await,
            af_core::error_code::INTERNAL_OPERATION_FAILED.as_str(),
            "{path}"
        );
    }
}

const ALLOWED: &str = "https://app.fixture.test";

fn acao(resp: &Response) -> Option<&str> {
    resp.headers()
        .get(http::header::ACCESS_CONTROL_ALLOW_ORIGIN)
        .and_then(|v| v.to_str().ok())
}

/// Configured dashboard origin gets tenant CORS headers and preflight without
/// `Access-Control-Allow-Credentials`; foreign preflights get no `ACAO` and
/// do not hit auth (`401`).
#[tokio::test]
async fn cors_allows_dashboard_origin_on_declared_browser_routes_without_credentials() {
    use http::header;
    const BROWSER_ROUTE: &str = "/v1/api-keys/ak_1";
    let router = Fleet::new().reporting(ALL_HEALTHY).router();

    let resp = send_cors(&router, Method::OPTIONS, BROWSER_ROUTE, Some(ALLOWED), true).await;
    assert!(resp.status().is_success());
    assert_eq!(acao(&resp), Some(ALLOWED));
    assert!(
        resp.headers()
            .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .is_none()
    );
    assert_eq!(
        resp.headers().get(header::ACCESS_CONTROL_MAX_AGE),
        Some(&header::HeaderValue::from_static("86400"))
    );
    assert!(resp.headers().get(header::VARY).is_some());

    let foreign = send_cors(
        &router,
        Method::OPTIONS,
        BROWSER_ROUTE,
        Some("https://evil.example"),
        true,
    )
    .await;
    assert_ne!(foreign.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(acao(&foreign), None);
    assert!(foreign.headers().get(header::VARY).is_some());
}

/// Browser-declared routes expose timing/ETag headers only to the dashboard
/// origin and emit `Vary: Origin` for foreign/originless callers.
#[tokio::test]
async fn cors_exposes_headers_to_dashboard_and_varies_for_other_callers() {
    use http::header;
    const BROWSER_ROUTE: &str = "/v1/api-keys/ak_1";
    let router = Fleet::new().reporting(ALL_HEALTHY).router();

    let matched = send_cors(&router, Method::DELETE, BROWSER_ROUTE, Some(ALLOWED), false).await;
    assert_eq!(acao(&matched), Some(ALLOWED));
    let exposed = matched
        .headers()
        .get(header::ACCESS_CONTROL_EXPOSE_HEADERS)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default();
    assert!(exposed.contains("server-timing") && exposed.contains("x-request-id"));

    for origin in [Some("https://evil.example"), None] {
        let resp = send_cors(&router, Method::DELETE, BROWSER_ROUTE, origin, false).await;
        assert_eq!(acao(&resp), None);
        assert!(resp.headers().get(header::VARY).is_some());
    }
}

/// Browser-declared stream routes emit CORS headers for the dashboard origin
/// without credentials and stay outside the API in-flight ceiling bucket.
#[tokio::test]
async fn cors_allows_dashboard_origin_on_stream_routes_without_credentials() {
    use http::header;
    const FLEET_STREAM: &str = "/v1/workspaces/0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d02/fleets/0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d03/turns/stream";
    let router = Fleet::new().reporting(ALL_HEALTHY).router();

    let preflight = send_cors(&router, Method::OPTIONS, FLEET_STREAM, Some(ALLOWED), true).await;
    assert!(preflight.status().is_success(), "{FLEET_STREAM}");
    assert_eq!(acao(&preflight), Some(ALLOWED));
    assert!(
        preflight
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
            .is_none()
    );
    let actual = send_cors(&router, Method::GET, FLEET_STREAM, Some(ALLOWED), false).await;
    let exposed = actual
        .headers()
        .get(header::ACCESS_CONTROL_EXPOSE_HEADERS)
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    assert!(exposed.contains("retry-after"), "got {exposed:?}");
    let foreign = send_cors(
        &router,
        Method::OPTIONS,
        FLEET_STREAM,
        Some("https://evil.example"),
        true,
    )
    .await;
    assert_eq!(acao(&foreign), None);
}

/// Server-only tenant routes and non-tenant planes emit no CORS headers even
/// when carrying the configured dashboard origin (`AUTH-CORS`).
#[tokio::test]
async fn cors_excludes_server_only_tenant_and_non_tenant_routes() {
    let router = Fleet::new().reporting(ALL_HEALTHY).router();
    for path in [
        "/healthz",
        "/v1/workspaces",
        "/v1/workspaces/0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d02/secrets",
        "/v1/workspaces/0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d02/members",
        "/v1/workspaces/0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d02/turns/stream",
        "/v1/workspaces/0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d02/fleets/0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d03/durable_tasks",
        "/v1/workspaces/0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d02/fleets/0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d03/schedules",
        "/v1/tenants/me/billing",
        "/v1/connectors/jira/callback",
        "/v1/admin/runners",
        "/v1/runners/me/heartbeat",
        "/v1/connectors/github/events",
    ] {
        let resp = send_cors(&router, Method::GET, path, Some(ALLOWED), false).await;
        assert_eq!(acao(&resp), None, "{path} must not emit ACAO");
    }
}

/// `WorkspaceRoute::Fleets` answers CORS for the configured dashboard origin alone.
#[tokio::test]
async fn the_create_route_answers_cors_for_the_dashboard_origin_alone() {
    const FLEETS: &str = "/v1/workspaces/0195b4ba-8d3a-7f13-8abc-2b3e1e0e9d02/fleets";
    let router = Fleet::new().reporting(ALL_HEALTHY).router();

    for req_method in ["POST", "GET"] {
        let resp = send_cors_method(
            &router,
            Method::OPTIONS,
            FLEETS,
            Some(ALLOWED),
            Some(req_method),
        )
        .await;
        assert!(resp.status().is_success(), "{req_method}");
        assert_eq!(acao(&resp), Some(ALLOWED));
        assert!(
            resp.headers()
                .get(http::header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
                .is_none()
        );
    }
    let foreign = send_cors(
        &router,
        Method::OPTIONS,
        FLEETS,
        Some("https://evil.example"),
        true,
    )
    .await;
    assert_eq!(acao(&foreign), None);
}

async fn send_cors(
    router: &axum::Router,
    method: Method,
    uri: &str,
    origin: Option<&str>,
    preflight: bool,
) -> Response {
    send_cors_method(router, method, uri, origin, preflight.then_some("DELETE")).await
}

#[expect(clippy::expect_used, reason = "test helper builds valid HTTP requests")]
async fn send_cors_method(
    router: &axum::Router,
    method: Method,
    uri: &str,
    origin: Option<&str>,
    preflight_method: Option<&str>,
) -> Response {
    use axum::body::Body;
    use http::{Request, header};
    use tower::ServiceExt as _;

    let mut req = Request::builder().method(method).uri(uri);
    if let Some(value) = origin {
        req = req.header(header::ORIGIN, value);
    }
    if let Some(m) = preflight_method {
        req = req.header(header::ACCESS_CONTROL_REQUEST_METHOD, m);
    }
    router
        .clone()
        .oneshot(req.body(Body::empty()).expect("request"))
        .await
        .expect("infallible")
}

#[tokio::test]
async fn trailing_slash_redirects_308_and_blocks_protocol_relative_open_redirect() {
    let router = Fleet::new().reporting(ALL_HEALTHY).router();
    let redirected = harness::send(&router, Method::GET, "/healthz/?a=1", None, "").await;
    assert_eq!(redirected.status(), StatusCode::PERMANENT_REDIRECT);
    assert_eq!(
        redirected
            .headers()
            .get(http::header::LOCATION)
            .and_then(|v| v.to_str().ok()),
        Some("/healthz?a=1")
    );
    let root = harness::send(&router, Method::GET, "/", None, "").await;
    assert_ne!(root.status(), StatusCode::PERMANENT_REDIRECT);
    let double_slash = harness::send(&router, Method::GET, "//evil.test/", None, "").await;
    assert_ne!(double_slash.status(), StatusCode::PERMANENT_REDIRECT);
}
