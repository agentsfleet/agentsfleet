//! `POST /v1/workspaces/{workspace_id}/connectors/{provider}/connect` — sending
//! a person to consent.
//!
//! Mints this round-trip's single-use nonce, signs a state binding it to the
//! workspace and to whoever pressed the button, and answers where the browser
//! should go. Nothing is stored under the provider's name and no token exists
//! yet: the round-trip finishes at [`super::callback`].
//!
//! # Both archetypes answer one field
//!
//! A consent screen and an App installation page are different destinations and
//! the same instruction — send the browser here — so `install_url` carries
//! either. Building the URL differs per archetype, and that is
//! `afd_connector`'s registry job, not this handler's.

use std::borrow::Cow;
use std::sync::Arc;

use afd_api_wire::connector::ConsentRedirect;
use afd_connector::callback::relay_uri;
use afd_connector::{Started, Starting};
use afd_credential::secrets::connector::{Connectors as _, Registry};
use axum::Json;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};

use super::{EVENT_WRITE, provider_of, state_secret, unconfigured};
use crate::auth::{PersonIdentity, WorkspaceContext};
use crate::handler::Refusal;
use crate::services::{TenantPlane, WorkspaceConnectors as _, WorkspaceSecrets as _};

/// `POST …/connectors/{provider}/connect`.
///
/// # Errors
/// `UZ-CONN-004` for a provider this daemon does not ship, `UZ-CONN-001` for
/// one this deployment has configured no app for, and the store refusals a
/// nonce mint can raise.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/workspaces/{workspace_id}/connectors/{provider}/connect",
    tag = afd_http::openapi::tag::CONNECTORS,
    operation_id = "connector_connect",
    summary = "Get a provider connection URL",
    description = concat!(
        "Returns a URL for connecting the workspace to the provider. Open the ",
        "URL in a browser. An unknown provider returns 404 `UZ-CONN-004`. An ",
        "unavailable provider returns 503 `UZ-CONN-001`. ",
    ),
    params(
        afd_http::openapi::path::WorkspaceProvider,
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = ConsentRedirect<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn start<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    person: PersonIdentity,
    Path((_workspace, provider_segment)): Path<(String, String)>,
) -> Result<Response, Refusal> {
    let provider = provider_of(&provider_segment)?;
    // Before the secret read and before the nonce: a deployment with no admin
    // workspace can configure no app, so there is nothing for the rest of this
    // to be doing. It is also the cheapest of the three refusals.
    let Some(admin) = services.platform_admin_workspace() else {
        return Err(unconfigured());
    };
    check_secret_host_conflicts(services.as_ref(), &owned.workspace, provider).await?;
    let secret = state_secret(&services, admin).await?;
    let redirect_uri = relay_uri(services.dashboard(), provider);

    let started = services
        .connectors()
        .start(
            Starting {
                admin,
                workspace: &owned.workspace,
                provider,
                subject: person.subject(),
                redirect_uri: &redirect_uri,
                secret: &secret,
            },
            services.now(),
        )
        .await
        .map_err(Refusal::at(EVENT_WRITE))?;

    match started {
        Started::Consent(install_url) => Ok(Json(ConsentRedirect {
            install_url: Cow::Owned(install_url),
        })
        .into_response()),
        Started::NotConfigured => Err(unconfigured()),
    }
}

async fn check_secret_host_conflicts<D: TenantPlane>(
    services: &D,
    workspace: &af_core::id::Uuid7,
    provider: afd_connector::Provider,
) -> Result<(), Refusal> {
    let Some(connector) = Registry::SHIPPED.resolve(provider.id()) else {
        return Ok(());
    };
    let allowed_hosts = connector.allowed_hosts();
    if allowed_hosts.is_empty() {
        return Ok(());
    }
    let holders = services
        .secrets()
        .find_host_holders(workspace, allowed_hosts)
        .await
        .map_err(Refusal::at(EVENT_WRITE))?;
    if let Some((secret_name, host)) = holders.first() {
        return Err(Refusal::conflict_sentence(
            af_core::error_code::SECRET_HOST_TAKEN,
            format!(
                "secret '{secret_name}' already signs in to {host}; delete or update it before connecting {}",
                provider.display_name()
            ),
            "host_held",
        ));
    }
    Ok(())
}
