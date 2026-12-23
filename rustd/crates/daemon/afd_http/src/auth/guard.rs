//! One middleware proves a principal through its selected strategy, then checks scope.

use afd_auth::gate::require_scope;
use afd_auth::principal::{Person, Principal};
use afd_auth::scope::Scope;
use axum::{
    extract::{Request, State},
    middleware::Next,
    response::{IntoResponse as _, Response},
};
use http::{HeaderValue, StatusCode, header::WWW_AUTHENTICATE};

use super::RequestAuthentication;
use crate::{envelope::ProblemResponse, request_id::RequestId, route::RouteMeta};

/// Authentication strategy and route policy, selected together when the route is mounted.
#[derive(Debug, Clone)]
pub struct Gate<A> {
    authentication: A,
    meta: RouteMeta,
    challenge: Option<Challenge>,
}

/// Where a refused caller is told to sign in (RFC 9728 §5.1). An AI app starts
/// sign-in from this header and from nothing else.
#[derive(Debug, Clone)]
pub struct Challenge {
    sign_in: HeaderValue,
    more_scope: HeaderValue,
}

impl Challenge {
    /// Points at `discovery`, asking for `scopes`.
    ///
    /// # Errors
    /// `discovery` holds a byte no header value may carry.
    pub fn new(
        discovery: &str,
        scopes: &[Scope],
    ) -> Result<Self, http::header::InvalidHeaderValue> {
        let scopes = scopes
            .iter()
            .map(|scope| scope.wire())
            .collect::<Vec<_>>()
            .join(" ");
        let asks = format!("resource_metadata=\"{discovery}\", scope=\"{scopes}\"");
        Ok(Self {
            sign_in: HeaderValue::try_from(format!("Bearer {asks}"))?,
            more_scope: HeaderValue::try_from(format!(
                "Bearer error=\"insufficient_scope\", {asks}"
            ))?,
        })
    }
}

impl<A> Gate<A> {
    /// Bind a concrete strategy to the route that declares its required scopes.
    pub const fn new(authentication: A, meta: RouteMeta) -> Self {
        Self {
            authentication,
            meta,
            challenge: None,
        }
    }

    /// Answers this route's refusals with where to sign in.
    #[must_use]
    pub fn with_challenge(mut self, challenge: Option<Challenge>) -> Self {
        self.challenge = challenge;
        self
    }

    /// Adds the sign-in challenge to a 401. A provider outage answers 503, where
    /// signing in again would fail too.
    fn challenged(&self, mut response: Response) -> Response {
        if response.status() == StatusCode::UNAUTHORIZED
            && let Some(challenge) = &self.challenge
        {
            let sign_in = challenge.sign_in.clone();
            response.headers_mut().insert(WWW_AUTHENTICATE, sign_in);
        }
        response
    }

    /// Asks for more scope, only when the person's GRANT is short. When the
    /// person holds too little, asking again would loop.
    fn asking_for_scope(
        &self,
        principal: &Principal,
        required: &[Scope],
        mut response: Response,
    ) -> Response {
        let grant_is_short = principal
            .person()
            .and_then(Person::grant)
            .is_some_and(|granted| !granted.satisfies_any(required));
        if grant_is_short && let Some(challenge) = &self.challenge {
            let more_scope = challenge.more_scope.clone();
            response.headers_mut().insert(WWW_AUTHENTICATE, more_scope);
        }
        response
    }
}

/// Authenticate through the route's strategy and apply the common scope check.
pub async fn prove<A: RequestAuthentication>(
    State(gate): State<Gate<A>>,
    request: Request,
    next: Next,
) -> Response {
    let (mut parts, body) = request.into_parts();
    let principal = match gate
        .authentication
        .authenticate(&mut parts, gate.meta)
        .await
    {
        Ok(principal) => principal,
        Err(refusal) => return gate.challenged(refusal.into_response()),
    };
    let required = gate.meta.scopes.required(&parts.method);
    if let Err(denied) = require_scope(&principal, required) {
        let refused = reject(
            gate.meta,
            denied.code(),
            denied.to_string(),
            "capability_refused",
        );
        return gate.asking_for_scope(&principal, required, refused);
    }
    parts.extensions.insert(principal.clone());
    let mut response = next.run(Request::from_parts(parts, body)).await;
    response.extensions_mut().insert(principal);
    response
}

/// Renders a typed authentication or authorization refusal for `meta`.
pub fn reject(
    meta: RouteMeta,
    code: af_core::error_code::ErrorCode,
    detail: impl Into<String>,
    event: &'static str,
) -> Response {
    let request_id = RequestId::current();
    let error_code = code.as_str();
    let request_id_field = request_id.as_str();
    let route = meta.template;
    if af_core::problem::Problem::of(code).status() >= 500 {
        tracing::warn!(error_code, request_id = request_id_field, route, event);
    } else {
        tracing::debug!(error_code, request_id = request_id_field, route, event);
    }
    ProblemResponse::new(code, detail, request_id).into_response()
}
