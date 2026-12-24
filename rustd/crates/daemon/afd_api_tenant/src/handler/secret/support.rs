//! Shared shapes, policy checks, and refusals for the workspace secret verbs.

use std::borrow::Cow;
use std::collections::BTreeMap;

use af_core::error_code::{ErrorCode, INVALID_REQUEST, SECRET_NAME_RESERVED};
use afd_api_wire::secret::StoreSecretRequest;
use afd_auth::{Principal, Scope, require_scope};
use afd_connector::Provider;
use afd_fleet_lifecycle::SecretAccess;
use afd_http::handler::Refusable;
use afd_vault::platform::{PlatformName, model_key};
use afd_vault::{Kind, SecretBody, SecretName, SecretSummary};
use axum::body::Bytes;
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::handler::Refusal;
use crate::services::{TenantPlane, WorkspaceConnectors as _};

use super::{DETAIL_BODY_REQUIRED, DETAIL_MALFORMED_JSON, EVENT_DELETE, STATE_REFERENCED};

const PLATFORM_KEY_ADMIN: &[Scope] = &[Scope::PlatformKeyAdmin];
const DISCONNECT: &[Scope] = &[Scope::ConnectorWrite];

/// Refusal sentence for writes to the daemon-managed checkpoint key.
pub(super) const DETAIL_NAME_RESERVED: &str =
    "this secret is managed by the platform; it cannot be created, replaced or deleted";
/// Guard sentence for deleting a connector row by secret name.
pub(super) const DETAIL_DISCONNECT_SCOPE: &str = "Requires scope connector:write";
const DETAIL_PLATFORM_KEY_SCOPE: &str = "Requires scope platform-key:admin";
/// Refusal sentence for writes to the name an app keeps its connection under.
const DETAIL_APP_NAME: &str = "This name belongs to an app; connect it from Apps & tools instead";
const DETAIL_KIND_REQUIRED: &str = "kind is required; use custom_secret, provider_key, custom_endpoint, platform_key, or webhook_secret";
const DETAIL_KIND_INVALID: &str = "unknown kind; use custom_secret, provider_key, custom_endpoint, platform_key, or webhook_secret";
const DETAIL_KIND_CONNECTION: &str =
    "connection secrets are managed by Connectors and cannot be written directly";
const DETAIL_KIND_ENCRYPTION_KEY: &str =
    "encryption_key secrets are managed by the platform and cannot be written directly";
const DETAIL_SYSTEM_WORKSPACE_KIND: &str =
    "the system workspace accepts only platform_key, provider_key, or custom_endpoint";
const DETAIL_PLATFORM_KEY_OUTSIDE_SYSTEM: &str =
    "platform_key secrets can only be stored in the system workspace";
const DETAIL_UNKNOWN_PLATFORM_KEY: &str = "unknown platform_key name; use one of mail-smtp, memory-openai, analytics-posthog, approval-signing, or a known app-, decision-, search-, or storage- key";

/// One stored projection, as the list emits it.
pub(super) fn summary<'a>(
    held: &'a SecretSummary,
    access: Option<&'a SecretAccess>,
) -> afd_api_wire::secret::SecretSummary<'a> {
    afd_api_wire::secret::SecretSummary {
        name: Cow::Borrowed(&held.name),
        created_at: held.created_at,
        kind: held.wire_kind(),
        provider: held.provider().map(Cow::Borrowed),
        base_url: held.base_url().map(Cow::Borrowed),
        host: held.host().map(Cow::Borrowed),
        shape: held.shape_str(),
        restricted_fleets: access
            .filter(|_| {
                let is_non_mcp_connection = matches!(held.kind(), Some(Kind::Connection))
                    && Provider::parse(&held.name).is_some();
                is_non_mcp_connection
                    || (held.kind() == Some(Kind::CustomSecret) && held.host().is_some())
            })
            .map(|access| {
                access.get(held.name.as_str()).map_or_default(|fleets| {
                    fleets
                        .iter()
                        .map(|fleet| afd_api_wire::secret::SecretFleet {
                            id: Cow::Owned(fleet.id.to_string()),
                            name: Cow::Borrowed(fleet.name.as_str()),
                        })
                        .collect()
                })
            }),
    }
}

/// Reads a generic JSON request body, refusing empty or malformed payloads.
pub(super) fn read_body<'b, T: Deserialize<'b>>(body: &'b Bytes) -> Result<T, Refusal> {
    if body.is_empty() {
        return Err(Refusal::malformed(DETAIL_BODY_REQUIRED));
    }
    afd_http::handler::read_body::<T>(body)
        .map_err(|_unreadable| Refusal::malformed(DETAIL_MALFORMED_JSON))
}

/// Reads a `POST /secrets` body, distinguishing a missing `kind` field from malformed JSON.
pub(super) fn read_store_body<'b>(body: &'b Bytes) -> Result<StoreSecretRequest<'b>, Refusal> {
    if body.is_empty() {
        return Err(Refusal::malformed(DETAIL_BODY_REQUIRED));
    }
    if let Ok(parsed) = afd_http::handler::read_body::<StoreSecretRequest<'b>>(body) {
        return Ok(parsed);
    }
    if let Ok(map) = serde_json::from_slice::<BTreeMap<&str, &RawValue>>(body) {
        let has_kind = map
            .get("kind")
            .is_some_and(|raw| raw.get().starts_with('"'));
        if map.contains_key("name") && map.contains_key("data") && !has_kind {
            return Err(Refusal::malformed(DETAIL_KIND_REQUIRED));
        }
    }
    Err(Refusal::malformed(DETAIL_MALFORMED_JSON))
}

/// Refuses any write (create, replace, delete) to the workspace's checkpoint key.
pub(super) fn writable_checkpoint(name: &SecretName) -> Result<(), Refusal> {
    if name.as_str() == afd_vault::CHECKPOINT_KEY_NAME {
        return Err(Refusal::coded(SECRET_NAME_RESERVED, DETAIL_NAME_RESERVED));
    }
    Ok(())
}

/// Refuses create or replace targeting the checkpoint key or a native connector's id.
pub(super) fn writable_name(name: &SecretName) -> Result<(), Refusal> {
    writable_checkpoint(name)?;
    if Provider::parse(name.as_str()).is_some() {
        return Err(Refusal::coded(INVALID_REQUEST, DETAIL_APP_NAME));
    }
    Ok(())
}

/// The provider `id` names, native or published.
pub(super) async fn provider_named<D: TenantPlane>(
    services: &D,
    id: &str,
    event: &'static str,
) -> Result<Option<Provider>, Refusal> {
    services
        .connectors()
        .mcp()
        .resolve(id)
        .await
        .map_err(Refusal::at(event))
}

/// Refuses create or replace targeting the name a published app keeps its
/// connection under.
pub(super) async fn unpublished_name<D: TenantPlane>(
    services: &D,
    name: &SecretName,
    event: &'static str,
) -> Result<(), Refusal> {
    provider_named(services, name.as_str(), event)
        .await?
        .map_or(Ok(()), |_app| {
            Err(Refusal::coded(SECRET_NAME_RESERVED, DETAIL_APP_NAME))
        })
}

/// Parses the `kind` stated on a create request, refusing non-route-writable kinds.
pub(super) fn parse_writable_kind(raw: &str) -> Result<Kind, Refusal> {
    match Kind::parse(raw) {
        Some(kind) if kind.is_route_writable() => Ok(kind),
        Some(Kind::Connection) => Err(Refusal::coded(INVALID_REQUEST, DETAIL_KIND_CONNECTION)),
        Some(Kind::EncryptionKey) => {
            Err(Refusal::coded(INVALID_REQUEST, DETAIL_KIND_ENCRYPTION_KEY))
        }
        _ => Err(Refusal::coded(INVALID_REQUEST, DETAIL_KIND_INVALID)),
    }
}

/// Refuses non-route-writable kinds and workspace-role mismatches discovered on
/// an existing row during `PUT`.
pub(super) fn check_stored_kind_writable(
    kind: Kind,
    is_system: bool,
    name: &SecretName,
) -> Result<(), Refusal> {
    match kind {
        Kind::Connection => return Err(Refusal::coded(INVALID_REQUEST, DETAIL_KIND_CONNECTION)),
        Kind::EncryptionKey => {
            return Err(Refusal::coded(INVALID_REQUEST, DETAIL_KIND_ENCRYPTION_KEY));
        }
        Kind::CustomSecret
        | Kind::ProviderKey
        | Kind::CustomEndpoint
        | Kind::PlatformKey
        | Kind::WebhookSecret => {}
    }
    if !is_system {
        if kind == Kind::PlatformKey {
            return Err(Refusal::coded(
                INVALID_REQUEST,
                DETAIL_PLATFORM_KEY_OUTSIDE_SYSTEM,
            ));
        }
        return Ok(());
    }
    match kind {
        Kind::PlatformKey | Kind::ProviderKey | Kind::CustomEndpoint => Ok(()),
        Kind::CustomSecret | Kind::WebhookSecret | Kind::Connection | Kind::EncryptionKey => {
            log_system_refusal("replace", name.as_str(), "disallowed_kind", INVALID_REQUEST);
            Err(Refusal::coded(
                INVALID_REQUEST,
                DETAIL_SYSTEM_WORKSPACE_KIND,
            ))
        }
    }
}

/// Requires `platform-key:admin` for any secret mutation inside the system workspace.
pub(super) fn require_system_scope(
    principal: &Principal,
    route: &'static str,
    name: &SecretName,
) -> Result<(), Refusal> {
    require_scope(principal, PLATFORM_KEY_ADMIN).map_err(|denied| {
        log_system_refusal(route, name.as_str(), "missing_scope", denied.code());
        Refusal::coded(denied.code(), DETAIL_PLATFORM_KEY_SCOPE)
    })
}

/// Enforces workspace-role and closed platform-key-name rules on create. `app`
/// is the provider an `app-<id>` name holds client credentials for.
pub(super) fn writable_create(
    principal: &Principal,
    is_system: bool,
    name: &SecretName,
    kind: Kind,
    app: Option<Provider>,
    storage_credential_name: &str,
) -> Result<(), Refusal> {
    if !is_system {
        if kind == Kind::PlatformKey {
            return Err(Refusal::coded(
                INVALID_REQUEST,
                DETAIL_PLATFORM_KEY_OUTSIDE_SYSTEM,
            ));
        }
        return Ok(());
    }
    require_system_scope(principal, "store", name)?;
    match kind {
        Kind::PlatformKey => check_known_platform_name(name, app, storage_credential_name),
        Kind::ProviderKey | Kind::CustomEndpoint => Ok(()),
        Kind::CustomSecret | Kind::WebhookSecret | Kind::Connection | Kind::EncryptionKey => {
            log_system_refusal("store", name.as_str(), "disallowed_kind", INVALID_REQUEST);
            Err(Refusal::coded(
                INVALID_REQUEST,
                DETAIL_SYSTEM_WORKSPACE_KIND,
            ))
        }
    }
}

fn check_known_platform_name(
    name: &SecretName,
    app: Option<Provider>,
    storage_credential_name: &str,
) -> Result<(), Refusal> {
    let connectors: Vec<&str> = app.iter().map(|provider| provider.id()).collect();
    let search_vendors: Vec<&str> = afd_fleet::run::web::VendorName::ALL
        .iter()
        .map(|v| v.name())
        .collect();
    if PlatformName::parse_known(
        name.as_str(),
        &connectors,
        afd_credential::provider::DECISION_API_IDS,
        &search_vendors,
        Some(storage_credential_name),
    )
    .is_ok()
    {
        Ok(())
    } else {
        log_system_refusal(
            "store",
            name.as_str(),
            "unknown_platform_key_name",
            INVALID_REQUEST,
        );
        Err(Refusal::coded(INVALID_REQUEST, DETAIL_UNKNOWN_PLATFORM_KEY))
    }
}

/// Enforces `model-<provider>` naming for model keys stored in the system workspace.
pub(super) fn check_system_model_name(
    is_system: bool,
    route: &'static str,
    name: &SecretName,
    body: &SecretBody,
) -> Result<(), Refusal> {
    if !is_system || !matches!(body.kind(), Kind::ProviderKey | Kind::CustomEndpoint) {
        return Ok(());
    }
    let expected = model_key(body.provider().unwrap_or_default());
    if name.as_str() != expected {
        log_system_refusal(
            route,
            name.as_str(),
            "model_key_name_mismatch",
            INVALID_REQUEST,
        );
        return Err(Refusal::coded_sentence(
            INVALID_REQUEST,
            format!("model keys in the system workspace must be named {expected}"),
        ));
    }
    Ok(())
}

/// Refuses a caller who may write secrets but may not disconnect a connector.
pub(super) fn may_disconnect(principal: &Principal) -> Result<(), Refusal> {
    require_scope(principal, DISCONNECT)
        .map_err(|denied| Refusal::coded(denied.code(), DETAIL_DISCONNECT_SCOPE))
}

/// The refusal a delete answers with, on either path.
pub(super) fn delete_refusal<E: Refusable>(referenced: bool, refused: E) -> Refusal {
    if referenced {
        Refusal::conflict_at(EVENT_DELETE, STATE_REFERENCED)(refused)
    } else {
        Refusal::at(EVENT_DELETE)(refused)
    }
}

fn log_system_refusal(
    route: &'static str,
    secret_name: &str,
    reason: &'static str,
    code: ErrorCode,
) {
    let (event, error_code) = (&"system_workspace_write_refused", code.as_str());
    tracing::warn!(event, error_code, route, secret_name, reason);
}

#[cfg(test)]
#[path = "support_tests.rs"]
mod tests;
