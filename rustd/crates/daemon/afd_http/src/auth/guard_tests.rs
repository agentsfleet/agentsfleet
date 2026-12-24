//! When a refusal tells an app to sign in, when it asks for more scope, and
//! when it says neither.

use af_core::error_code;
use afd_auth::scope::{Scope, parse_claim};
use afd_auth::{Person, PersonCredential, Principal, Subject};
use axum::Router;
use axum::body::Body;
use axum::extract::Request;
use axum::middleware::from_fn_with_state;
use axum::response::Response;
use axum::routing::post;
use http::request::Parts;
use http::{StatusCode, header::WWW_AUTHENTICATE};
use tower::ServiceExt as _;

use super::{
    AlreadyProven, AuthenticationResult, Challenge, Gate, RequestAuthentication, prove, reject,
};
use crate::route::{McpRoute, RouteMeta};

const DISCOVERY: &str = "https://mcp.fixture.test/.well-known/oauth-protected-resource/mcp";
const ASKS: &str = "resource_metadata=\"https://mcp.fixture.test/.well-known/oauth-protected-resource/mcp\", scope=\"fleet:read fleet:write\"";

/// What the strategy in front of the route decides.
#[derive(Debug, Clone)]
enum Verdict {
    Proven(Principal),
    Refused(error_code::ErrorCode),
}

impl RequestAuthentication for Verdict {
    fn authenticate(
        &self,
        _parts: &mut Parts,
        route: RouteMeta,
    ) -> impl Future<Output = AuthenticationResult> + Send {
        std::future::ready(match self {
            Self::Proven(principal) => Ok(principal.clone()),
            Self::Refused(code) => Err(reject(route, *code, "refused", "fixture").into()),
        })
    }
}

/// A person holding `live`, through an app they granted `granted` when named.
fn caller(live: &str, granted: Option<&str>) -> Verdict {
    let credential = granted.map_or(PersonCredential::CliSession, |granted| {
        PersonCredential::McpGrant {
            granted: parse_claim(granted),
        }
    });
    let tenant = af_core::id::Uuid7::parse("0193c5e0-0000-7000-8000-000000001234");
    let (Ok(tenant), Ok(subject)) = (tenant, Subject::new("user_fixture")) else {
        unreachable!("the fixture identifiers are well formed");
    };
    let scopes = parse_claim(live);
    Verdict::Proven(Principal::Person(Person::new(
        credential, tenant, subject, scopes,
    )))
}

/// The status and the challenge the MCP endpoint's guard answers with.
async fn answered<S: RequestAuthentication>(strategy: S) -> (StatusCode, Option<String>) {
    let response = response_to(strategy).await;
    let challenge = response
        .headers()
        .get(WWW_AUTHENTICATE)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    (response.status(), challenge)
}

async fn response_to<S: RequestAuthentication>(strategy: S) -> Response {
    let challenge = Challenge::new(DISCOVERY, &[Scope::FleetRead, Scope::FleetWrite]).ok();
    let gate = Gate::new(strategy, McpRoute::Endpoint.meta()).with_challenge(challenge);
    let router = Router::new()
        .route("/mcp", post(async || StatusCode::OK))
        .layer(from_fn_with_state(gate, prove::<S>));
    let mut request = Request::new(Body::empty());
    *request.method_mut() = http::Method::POST;
    *request.uri_mut() = http::Uri::from_static("/mcp");
    let Ok(response) = router.oneshot(request).await;
    response
}

#[tokio::test]
async fn a_refused_credential_is_told_where_to_sign_in() {
    let refused = answered(Verdict::Refused(error_code::AUTH_UNAUTHORIZED)).await;
    assert_eq!(
        refused,
        (StatusCode::UNAUTHORIZED, Some(format!("Bearer {ASKS}")))
    );
}

/// Nothing but the endpoint's own guard can put a caller on a tool's request.
#[tokio::test]
async fn a_tool_request_with_no_proven_caller_is_refused() {
    let refused = response_to(AlreadyProven).await;
    assert_eq!(refused.status(), StatusCode::UNAUTHORIZED);
    let body = axum::body::to_bytes(refused.into_body(), usize::MAX).await;
    let problem = body
        .ok()
        .and_then(|body| serde_json::from_slice::<serde_json::Value>(&body).ok());
    assert_eq!(
        problem
            .as_ref()
            .and_then(|problem| problem.get("error_code"))
            .and_then(serde_json::Value::as_str),
        Some(error_code::AUTH_UNAUTHORIZED.as_str()),
        "{problem:?}"
    );
}

/// Signing in again would meet the same outage.
#[tokio::test]
async fn an_outage_carries_no_challenge() {
    let refused = answered(Verdict::Refused(error_code::AUTH_UNAVAILABLE)).await;
    assert_eq!(refused, (StatusCode::SERVICE_UNAVAILABLE, None));
}

#[tokio::test]
async fn only_a_short_grant_asks_for_more_scope() {
    let short_grant = answered(caller("", Some("openid"))).await;
    assert_eq!(
        short_grant,
        (
            StatusCode::FORBIDDEN,
            Some(format!("Bearer error=\"insufficient_scope\", {ASKS}"))
        )
    );

    let short_person = answered(caller("", Some("fleet:read"))).await;
    assert_eq!(short_person, (StatusCode::FORBIDDEN, None));

    let no_app = answered(caller("", None)).await;
    assert_eq!(no_app, (StatusCode::FORBIDDEN, None));

    let allowed = answered(caller("fleet:read", Some("fleet:read"))).await;
    assert_eq!(allowed, (StatusCode::OK, None));
}
