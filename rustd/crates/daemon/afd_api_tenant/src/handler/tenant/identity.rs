//! `GET /v1/users/me` — the one read that answers who the caller is.
//!
//! # Who may call it, and why no scope says so
//!
//! Every person credential may, and that is the whole rule: the extractor is
//! [`PersonIdentity`], the widest of the four class policies, so a browser
//! session, a tenant api-key and a command-line credential all reach this
//! handler and a runner token does not. The route table asks for no capability,
//! because "may you read your own name" is not a question a capability can be
//! short for — and a scope here would break the client that uses this route to
//! prove a fresh login, which is any terminal, capability or none.
//!
//! An `ak_` API key is deliberately admitted rather than refused. It resolves to
//! the person who created it, so answering with that person is the honest
//! reply; the `credential` field says which class asked, so a caller can tell a
//! terminal's answer from an automation's.
//!
//! # Nothing here is echoed
//!
//! The request carries no body, no query and no path parameter. Every field in
//! the reply comes from the row the proven subject names or from the principal
//! the guard built, so there is no input to validate and no field a caller can
//! steer.

use std::borrow::Cow;
use std::sync::Arc;

use afd_api_wire::identity::{CurrentUserResponse, credential_class};
use afd_auth::principal::{Person, PersonCredential};
use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse as _, Response};

use crate::auth::PersonIdentity;
use crate::handler::Refusal;
use crate::services::{TenantPlane, TenantWorkspaces as _};

/// The scoped event this read's failures are logged under.
const EVENT_PROFILE: &str = "caller_profile_unresolved";

/// `GET /v1/users/me` — the person, the tenant, and how they proved it.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/users/me",
    tag = afd_http::openapi::tag::USERS,
    operation_id = "get_current_user",
    summary = "Read the current user",
    description = concat!(
        "Returns your user, account, credential type, and permissions. Accepts OIDC ",
        "sessions (browser and CLI) and account API keys. API keys identify their ",
        "owner. Use this endpoint to check whether a credential works; no additional ",
        "permission is required.",
    ),
    params(
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = CurrentUserResponse<'_>),
        (status = 401, description = afd_http::openapi::UNAUTHORIZED),
        (status = 403, description = afd_http::openapi::UNKNOWN_SUBJECT),
        (status = 429, description = afd_http::openapi::TOO_MANY_REQUESTS),
        (status = 500, description = afd_http::openapi::INTERNAL),
        (status = 503, description = afd_http::openapi::UNAVAILABLE),
    ),
))]
pub(crate) async fn current<D: TenantPlane>(
    State(services): State<Arc<D>>,
    identity: PersonIdentity,
) -> Result<Response, Refusal> {
    let person = identity.person();
    let profile = services
        .workspace_directory()
        .user_of(person.subject().as_str())
        .await
        .map_err(Refusal::at(EVENT_PROFILE))?;

    Ok(Json(CurrentUserResponse {
        user_id: Cow::Borrowed(profile.id.as_str()),
        email: Cow::Borrowed(&profile.email),
        display_name: profile.display_name.as_deref().map(Cow::Borrowed),
        tenant_id: Cow::Borrowed(profile.tenant.as_str()),
        tenant_name: Cow::Borrowed(&profile.tenant_name),
        credential: Cow::Borrowed(class_of(person.credential())),
        scopes: scopes_of(person),
    })
    .into_response())
}

/// What this caller may do, in the spelling scopes are claimed under.
///
/// Beside [`class_of`] because the two are the response's only DERIVED fields —
/// everything else is a column — and both are worth a test that does not need a
/// datastore to reach them.
fn scopes_of(person: &Person) -> Vec<Cow<'static, str>> {
    person
        .scopes()
        .iter()
        .map(|scope| Cow::Borrowed(scope.wire()))
        .collect()
}

/// The wire word for the class that proved this caller.
///
/// Total over [`PersonCredential`], so a fifth credential class does not
/// compile until somebody has said what this route calls it. A session token's
/// workspace ceiling is ignored on purpose: a session narrowed to one workspace
/// is still a session, and the field names the CLASS rather than its reach. An
/// MCP grant takes the session's word because a person signed in to give it; no
/// tool reaches this route, so no client reads it.
const fn class_of(credential: &PersonCredential) -> &'static str {
    match credential {
        PersonCredential::SessionToken { .. }
        | PersonCredential::CliSession
        | PersonCredential::McpGrant { .. } => credential_class::SESSION_TOKEN,
        PersonCredential::TenantApiKey => credential_class::TENANT_API_KEY,
    }
}
