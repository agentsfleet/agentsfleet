//! Route-scoped authentication for `POST /v1/cli-credentials`.
//!
//! Accepts EITHER:
//! 1. Any standard tenant-plane bearer (dashboard session JWT passes `FreshSession`;
//!    `afc_` and `agt_t` are refused by `FreshSession` with `DETAIL_SESSION_REQUIRED`), OR
//! 2. A Clerk OAuth 2.0 `id_token` (`iss == issuer`, `aud == client_id`) minted by
//!    `agentsfleet login`, whose live scopes are resolved from the identity provider on
//!    `oidc_subject` (refusing deleted/0-scope accounts with `403`).
//!
//! Mounted ONLY on `TenantRoute::CliCredentials` so an OAuth `id_token` (`aud == client_id`)
//! is never accepted on any other API route.

use std::sync::Arc;

use afd_auth::{Plane, Principal, principal::Person};
use afd_http::auth::{
    AuthenticationResult, Authenticator as _, RequestAuthentication, bearer_header, reject,
};
use afd_http::route::RouteMeta;
use http::request::Parts;

use crate::services::{TenantPlane, TerminalCredentials as _};

const DETAIL_NO_AUTHORIZED_SCOPES: &str = "User account has no authorized scopes";

/// Authentication strategy mounted solely on `POST /v1/cli-credentials`.
#[derive(Debug)]
pub struct CliCredentialMintAuthentication<D> {
    services: Arc<D>,
}

impl<D> CliCredentialMintAuthentication<D> {
    /// Shares the plane's authenticator and user directory for CLI credential minting.
    #[must_use]
    pub const fn new(services: Arc<D>) -> Self {
        Self { services }
    }
}

impl<D> Clone for CliCredentialMintAuthentication<D> {
    fn clone(&self) -> Self {
        Self {
            services: Arc::clone(&self.services),
        }
    }
}

impl<D: TenantPlane> RequestAuthentication for CliCredentialMintAuthentication<D> {
    async fn authenticate(&self, parts: &mut Parts, route: RouteMeta) -> AuthenticationResult {
        let header = bearer_header(parts, route, Plane::Tenant)?;
        match self
            .services
            .authenticator()
            .authenticate(Plane::Tenant, header)
            .await
        {
            Ok(principal) => Ok(principal),
            Err(afd_auth::Error::InvalidOrMissingToken) if header.is_some() => {
                let (subject, scopes) = self
                    .services
                    .authenticator()
                    .verify_cli_oauth(header)
                    .await
                    .map_err(|error| {
                        reject(route, error.code(), error.detail(), "credential_refused")
                    })?;
                if scopes.is_empty() {
                    return Err(reject(
                        route,
                        af_core::error_code::AUTH_FORBIDDEN,
                        DETAIL_NO_AUTHORIZED_SCOPES,
                        "cli_oauth_scopes_empty",
                    )
                    .into());
                }
                let user = self
                    .services
                    .cli_credentials()
                    .user_of(subject.as_str())
                    .await
                    .map_err(|error| {
                        reject(
                            route,
                            error.code(),
                            error.detail(),
                            "cli_oauth_subject_unresolved",
                        )
                    })?;
                Ok(Principal::Person(Person::from_cli_oauth(
                    user.tenant,
                    subject,
                    scopes,
                )))
            }
            Err(error) => {
                Err(reject(route, error.code(), error.detail(), "credential_refused").into())
            }
        }
    }
}
