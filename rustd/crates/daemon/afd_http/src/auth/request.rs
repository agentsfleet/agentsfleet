//! The router mounts bearer authentication on ordinary guarded routes and the initial runner opening.
//! Tenant API keys, browser sessions, CLI credentials and runner tokens use the existing registry.
//! Secondary native runner streams use connection authentication instead, and an MCP tool's request
//! arrives with its caller already proven; scope checking stays common.

use std::sync::Arc;

use afd_auth::{Plane, Principal};
use http::{header::AUTHORIZATION, request::Parts};

use super::{Authenticator as _, guard::reject};
use crate::{route::RouteMeta, services::Shared};

/// The proved principal, or a complete, typed HTTP refusal.
///
/// An unguarded route mounts no strategy, so every strategy proves a principal.
pub type AuthenticationResult = Result<Principal, crate::handler::Refusal>;

/// A route chooses its strategy once at mount time; no request path selects policy.
pub trait RequestAuthentication: Clone + Send + Sync + std::fmt::Debug + 'static {
    /// Prove request metadata, leaving body bytes to the bounded handler.
    fn authenticate(
        &self,
        parts: &mut Parts,
        route: RouteMeta,
    ) -> impl Future<Output = AuthenticationResult> + Send;
}

/// Used by the API router and by `RunnerStreamAuthentication` before a native session is bound.
/// It proves the credential class and identity; the common middleware checks route permissions.
#[derive(Debug)]
pub struct BearerAuthentication<D> {
    services: Arc<D>,
    plane: Plane,
}

impl<D> BearerAuthentication<D> {
    /// Share the same authenticator and directory as the rest of the API,
    /// proving credentials of the plane the route's guard names.
    #[must_use]
    pub const fn new(services: Arc<D>, plane: Plane) -> Self {
        Self { services, plane }
    }
}

impl<D> Clone for BearerAuthentication<D> {
    fn clone(&self) -> Self {
        Self {
            services: Arc::clone(&self.services),
            plane: self.plane,
        }
    }
}

/// Extracts the `Authorization` header as UTF-8, or rejects unreadable bytes with `plane`'s refusal.
///
/// # Errors
/// Returns a typed refusal carrying `plane`'s error code if the header is non-UTF-8.
pub fn bearer_header(
    parts: &Parts,
    route: RouteMeta,
    plane: Plane,
) -> Result<Option<&str>, crate::handler::Refusal> {
    match parts
        .headers
        .get(AUTHORIZATION)
        .map(http::HeaderValue::to_str)
        .transpose()
    {
        Ok(header) => Ok(header),
        Err(source) => {
            // The header failure is observed at the HTTP boundary; no token bytes enter the refusal.
            tracing::debug!(event = "credential_header_unreadable", reason = %source);
            let refusal = plane.refusal();
            Err(reject(
                route,
                refusal.code(),
                refusal.detail(),
                "credential_refused",
            )
            .into())
        }
    }
}

impl<D: Shared> RequestAuthentication for BearerAuthentication<D> {
    async fn authenticate(&self, parts: &mut Parts, route: RouteMeta) -> AuthenticationResult {
        let plane = self.plane;
        let header = bearer_header(parts, route, plane)?;
        self.services
            .authenticator()
            .authenticate(plane, header)
            .await
            .map_err(|error| {
                reject(route, error.code(), error.detail(), "credential_refused").into()
            })
    }
}

/// A caller the MCP endpoint's own guard has already proven, read from the
/// request that endpoint built and never from a header.
#[derive(Debug, Clone, Copy)]
pub struct AlreadyProven;

impl RequestAuthentication for AlreadyProven {
    fn authenticate(
        &self,
        parts: &mut Parts,
        route: RouteMeta,
    ) -> impl Future<Output = AuthenticationResult> + Send {
        let proven = parts.extensions.get::<Principal>().cloned();
        std::future::ready(proven.ok_or_else(|| {
            let refusal = Plane::Mcp.refusal();
            reject(
                route,
                refusal.code(),
                refusal.detail(),
                "credential_refused",
            )
            .into()
        }))
    }
}
