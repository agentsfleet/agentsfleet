//! `DELETE /v1/workspaces/{workspace_id}/secrets/{name}` — removing a secret
//! or disconnecting the connector whose handle it holds.

use std::sync::Arc;

use afd_connector::Forgotten;
use afd_vault::{Deleted, SecretName};
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;

use crate::auth::{Acting, WorkspaceContext};
use crate::handler::Refusal;
use crate::services::{TenantPlane, WorkspaceConnectors as _, WorkspaceSecrets as _};

use super::support::{
    connection_named, delete_refusal, may_disconnect, require_system_scope, writable_checkpoint,
};
use super::{EVENT_DELETE, SecretPath};

/// `DELETE /v1/workspaces/{workspace_id}/secrets/{name}` — remove one.
#[cfg_attr(feature = "openapi", utoipa::path(
    delete,
    path = "/v1/workspaces/{workspace_id}/secrets/{name}",
    tag = afd_http::openapi::tag::SECRETS,
    operation_id = "delete_workspace_secret",
    summary = "Delete a secret from the workspace vault",
    description = concat!(
        "Deletes a secret; missing secrets also return 204. Models still using it cause 409 ",
        "`UZ-VAULT-004`. Deleting a connector's `{provider}` secret also removes its event ",
        "routing and requires `connector:write`. The workspace's `encryption-checkpoint` ",
        "returns 403 `UZ-VAULT-006` and stays.",
    ),
    params(
        afd_http::openapi::path::Secret,
    ),
    responses(
        (status = 204, description = afd_http::openapi::NO_CONTENT),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn remove<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Acting(principal): Acting,
    Path(SecretPath { name }): Path<SecretPath>,
) -> Result<Response, Refusal> {
    let name = SecretName::parse(&name).map_err(Refusal::at(EVENT_DELETE))?;
    writable_checkpoint(&name)?;
    if services.platform_admin_workspace() == Some(&owned.workspace) {
        require_system_scope(&principal, "delete", &name)?;
    }
    let connection = if name.as_str().ends_with("-mcp") {
        services
            .connectors()
            .mcp()
            .resolve(name.as_str())
            .await
            .map_err(Refusal::at(EVENT_DELETE))?
    } else {
        connection_named(&name)
    };
    if let Some(provider) = connection {
        may_disconnect(&principal)?;
        return match services
            .connectors()
            .forget(&owned.workspace, provider)
            .await
        {
            Ok(Forgotten::Disconnected | Forgotten::AlreadyAbsent) => {
                Ok(StatusCode::NO_CONTENT.into_response())
            }
            Err(refused) => Err(delete_refusal(refused.is_still_referenced(), refused)),
        };
    }

    match services.secrets().remove(&owned.workspace, &name).await {
        Ok(Deleted::Removed | Deleted::AlreadyAbsent) => Ok(StatusCode::NO_CONTENT.into_response()),
        Err(refused) => Err(delete_refusal(refused.is_still_referenced(), refused)),
    }
}
