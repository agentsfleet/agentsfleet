//! The workspace's secrets over HTTP: store, list, replace, delete.
//!
//! Four verbs across two templates, and not one of them returns a stored value:
//! a secret is write-only, so there is no read handler here to have got wrong.

use std::borrow::Cow;
use std::sync::Arc;

#[cfg(feature = "openapi")]
use afd_api_wire::secret::StoreSecretRequest;
use afd_api_wire::secret::{ReplaceSecretRequest, SecretsResponse, StoredSecretResponse};
use afd_vault::{ReplaceHost, SecretBody, SecretName};
use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::response::{IntoResponse as _, Response};
use http::StatusCode;
use serde::Deserialize;

use crate::auth::{Acting, PersonIdentity, WorkspaceContext};
use crate::handler::Refusal;
use crate::services::{TenantPlane, WorkspaceFleets as _, WorkspaceSecrets as _};

mod delete;
mod host;
mod support;

#[cfg(feature = "openapi")]
pub(crate) use self::delete::__path_remove;
pub(crate) use self::delete::remove;

use host::{
    check_connected_app_host, check_put_connected_app_host, host_conflict_refusal, parse_replaces,
    peek_custom_secret_host, put_host_conflict_refusal,
};
use support::{
    check_stored_kind_writable, check_system_model_name, parse_writable_kind, read_body,
    read_store_body, require_system_scope, summary, writable_create, writable_name,
};

const EVENT_STORE: &str = "secret_store_failed";
const EVENT_LIST: &str = "secret_list_failed";
const EVENT_ACCESS: &str = "secret_access_failed";
const EVENT_REPLACE: &str = "secret_replace_failed";
pub(super) const EVENT_DELETE: &str = "secret_delete_failed";

/// Conflict state for a secret still referenced by model registry entries.
pub(crate) const STATE_REFERENCED: &str = "referenced";
/// Conflict state for a sign-in host already claimed by another secret or connector.
pub(crate) const STATE_HOST_HELD: &str = "host_held";

/// Refusal sentence for unreadable JSON.
pub const DETAIL_MALFORMED_JSON: &str = "Request body is not valid JSON";
/// Refusal sentence for an empty body.
pub const DETAIL_BODY_REQUIRED: &str = "request body is required";

/// The `{name}` path segment carried by item routes.
#[derive(Debug, Deserialize)]
pub struct SecretPath {
    /// The secret named in the path, still text.
    pub name: String,
}

/// The body `store` answers a success with, bound to its `OpenAPI` annotation.
pub(crate) type StoredSecret = StoredSecretResponse<'static>;

/// `POST /v1/workspaces/{workspace_id}/secrets` — store one under a free name.
#[cfg_attr(feature = "openapi", utoipa::path(
    post,
    path = "/v1/workspaces/{workspace_id}/secrets",
    tag = afd_http::openapi::tag::SECRETS,
    operation_id = "store_workspace_secret",
    summary = "Store a workspace secret",
    description = concat!(
        "Creates an encrypted secret with an explicit `kind`; values are never returned. ",
        "Send a nonempty JSON object in `data`, up to 4 KiB. Invalid shapes return ",
        "`UZ-VAULT-001`; oversized values return `UZ-VAULT-002`.\n\n",
        "An existing name returns 409 `UZ-VAULT-005` without changing it. A host already ",
        "held by another `custom_secret` or connected app returns 409 `UZ-VAULT-007` unless ",
        "`replaces` names the existing `custom_secret`. The name `encryption-checkpoint` is ",
        "platform-managed and returns 403 `UZ-VAULT-006`.",
    ),
    request_body = StoreSecretRequest<'_>,
    params(
        afd_http::openapi::path::Workspace,
    ),
    responses(
        (status = 201, description = afd_http::openapi::CREATED, body = StoredSecretResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn store<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Acting(principal): Acting,
    body: Bytes,
) -> Result<(StatusCode, Json<StoredSecret>), Refusal> {
    let request = read_store_body(&body)?;
    let name = SecretName::parse(&request.name).map_err(Refusal::at(EVENT_STORE))?;
    writable_name(&name)?;
    let kind = parse_writable_kind(&request.kind)?;
    let is_system = services.platform_admin_workspace() == Some(&owned.workspace);
    writable_create(
        &principal,
        is_system,
        &name,
        kind,
        services.storage_credential_name(),
    )?;
    let secret = SecretBody::parse(request.data, kind).map_err(Refusal::at(EVENT_STORE))?;
    check_system_model_name(is_system, "store", &name, &secret)?;
    let replaces = parse_replaces(request.replaces.as_deref(), &name, &secret, EVENT_STORE)?;
    if let Some(host) = secret.host() {
        check_connected_app_host(services.as_ref(), &owned.workspace, host, EVENT_STORE).await?;
    }
    write_created(
        services.as_ref(),
        &owned.workspace,
        &name,
        &secret,
        replaces.as_ref(),
    )
    .await?;

    Ok((
        StatusCode::CREATED,
        Json(StoredSecretResponse {
            name: Cow::Owned(name.into_string()),
        }),
    ))
}

async fn write_created<D: TenantPlane>(
    services: &D,
    workspace: &af_core::id::Uuid7,
    name: &SecretName,
    secret: &SecretBody,
    replaces: Option<&SecretName>,
) -> Result<(), Refusal> {
    write_created_with(
        services.secrets(),
        services.now(),
        workspace,
        name,
        secret,
        replaces,
    )
    .await
}

pub(super) async fn write_created_with<S: crate::services::WorkspaceSecrets>(
    secrets: &S,
    now: jiff::Timestamp,
    workspace: &af_core::id::Uuid7,
    name: &SecretName,
    secret: &SecretBody,
    replaces: Option<&SecretName>,
) -> Result<(), Refusal> {
    if let (Some(old_name), Some(host)) = (replaces, secret.host()) {
        match secrets
            .store_replacing(workspace, name, secret, old_name, host, now)
            .await
        {
            Ok(ReplaceHost::Replaced) => Ok(()),
            Ok(ReplaceHost::NotHeld) => {
                Err(host_conflict_refusal(secrets, workspace, host, EVENT_STORE).await)
            }
            Err(fault) if fault.is_host_taken() => {
                Err(host_conflict_refusal(secrets, workspace, host, EVENT_STORE).await)
            }
            Err(fault) => Err(Refusal::at(EVENT_STORE)(fault)),
        }
    } else {
        match secrets.store(workspace, name, secret, now).await {
            Ok(()) => Ok(()),
            Err(fault) if fault.is_host_taken() => {
                let host = secret.host().unwrap_or_default();
                Err(host_conflict_refusal(secrets, workspace, host, EVENT_STORE).await)
            }
            Err(fault) => Err(Refusal::at(EVENT_STORE)(fault)),
        }
    }
}

/// `GET /v1/workspaces/{workspace_id}/secrets` — the descriptors, never a value.
#[cfg_attr(feature = "openapi", utoipa::path(
    get,
    path = "/v1/workspaces/{workspace_id}/secrets",
    tag = afd_http::openapi::tag::SECRETS,
    operation_id = "list_workspace_secrets",
    summary = "List secrets stored for a workspace",
    description = concat!(
        "Returns secret names and non-secret details. Secret values are never ",
        "returned. ",
    ),
    params(
        afd_http::openapi::path::Workspace,
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = SecretsResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn list<D: TenantPlane>(
    State(services): State<Arc<D>>,
    identity: PersonIdentity,
    WorkspaceContext(owned): WorkspaceContext,
) -> Result<Response, Refusal> {
    let reads_fleets = identity
        .person()
        .scopes()
        .satisfies_any(&[afd_auth::Scope::FleetRead]);
    // Sequential awaits prevent holding two simultaneous Postgres connections
    // inside one HTTP request (`CNX` pool-deadlock defense). Run the optional
    // fleet-access read before propagating a secrets-list error so operators
    // still observe an access-store outage on fleet-reader calls.
    let listed = services.secrets().list(&owned.workspace).await;
    let access = if reads_fleets {
        match services.fleets().secret_access(&owned.workspace).await {
            Ok(access) => Some(access),
            Err(fault) => {
                let error_code = fault.code();
                let (error_code, event, message) = (
                    error_code.as_str(),
                    &EVENT_ACCESS,
                    format_args!("fleet secret access read failed"),
                );
                tracing::warn!(message, error_code, event);
                None
            }
        }
    } else {
        None
    };
    let held = listed.map_err(Refusal::at(EVENT_LIST))?;
    Ok(Json(SecretsResponse {
        secrets: held.iter().map(|s| summary(s, access.as_ref())).collect(),
    })
    .into_response())
}

/// `PUT /v1/workspaces/{workspace_id}/secrets/{name}` — replace the whole body.
#[cfg_attr(feature = "openapi", utoipa::path(
    put,
    path = "/v1/workspaces/{workspace_id}/secrets/{name}",
    tag = afd_http::openapi::tag::SECRETS,
    operation_id = "replace_workspace_secret",
    summary = "Replace a secret's stored body",
    description = concat!(
        "Replaces the entire secret with the JSON object in `data` while keeping its stored ",
        "`kind`. Omitted fields are removed. A missing name returns `UZ-VAULT-003` without ",
        "creating it. A host held by another secret or connector returns 409 `UZ-VAULT-007`. ",
        "The workspace's `encryption-checkpoint` returns 403 `UZ-VAULT-006` and keeps its value.",
    ),
    request_body = ReplaceSecretRequest<'_>,
    params(
        afd_http::openapi::path::Secret,
    ),
    responses(
        (status = 200, description = afd_http::openapi::OK, body = StoredSecretResponse<'_>),
        (status = 400, description = afd_http::openapi::BAD_REQUEST),
        (status = 404, description = afd_http::openapi::NOT_FOUND),
        (status = 409, description = afd_http::openapi::CONFLICT),
        (status = 413, description = afd_http::openapi::PAYLOAD_TOO_LARGE),
        afd_http::openapi::GuardedFailures,
    ),
))]
pub(crate) async fn replace<D: TenantPlane>(
    State(services): State<Arc<D>>,
    WorkspaceContext(owned): WorkspaceContext,
    Acting(principal): Acting,
    Path(SecretPath { name }): Path<SecretPath>,
    body: Bytes,
) -> Result<Response, Refusal> {
    let name = SecretName::parse(&name).map_err(Refusal::at(EVENT_REPLACE))?;
    writable_name(&name)?;
    let is_system = services.platform_admin_workspace() == Some(&owned.workspace);
    if is_system {
        require_system_scope(&principal, "replace", &name)?;
    }
    let request = read_body::<ReplaceSecretRequest<'_>>(&body)?;
    SecretBody::check_object_bounds(request.data).map_err(Refusal::at(EVENT_REPLACE))?;
    let peeked_host = (!is_system)
        .then(|| peek_custom_secret_host(request.data))
        .flatten();
    if let Some(host) = peeked_host.as_deref() {
        check_put_connected_app_host(services.as_ref(), &owned.workspace, &name, host).await?;
    }
    let name_for_check = name.clone();
    let raw_data = request.data;
    let outcome = services
        .secrets()
        .replace_locked(&owned.workspace, &name, move |stored_kind| {
            check_stored_kind_writable(stored_kind, is_system, &name_for_check)?;
            let parsed =
                SecretBody::parse(raw_data, stored_kind).map_err(Refusal::at(EVENT_REPLACE))?;
            check_system_model_name(is_system, "replace", &name_for_check, &parsed)?;
            Ok(parsed)
        })
        .await;
    match outcome {
        Ok(Ok(())) => Ok(Json(StoredSecretResponse {
            name: Cow::Borrowed(name.as_str()),
        })
        .into_response()),
        Ok(Err(refused)) => Err(refused),
        Err(fault) if fault.is_host_taken() => {
            let host = peeked_host.as_deref().unwrap_or_default();
            Err(put_host_conflict_refusal(
                services.secrets(),
                &owned.workspace,
                host,
                EVENT_REPLACE,
            )
            .await)
        }
        Err(fault) => Err(Refusal::at(EVENT_REPLACE)(fault)),
    }
}

#[cfg(all(test, feature = "openapi"))]
mod contract;
