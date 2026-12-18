//! Host-binding and connected-app conflict helpers for workspace secret handlers.

use std::borrow::Cow;

use af_core::error_code::{INVALID_REQUEST, SECRET_HOST_TAKEN};
use af_core::id::Uuid7;
use afd_connector::Provider;
use afd_credential::secrets::connector::{Connector as _, Registry};
use afd_vault::{Kind, SecretBody, SecretName};
use serde::Deserialize;
use serde_json::value::RawValue;

use crate::handler::Refusal;
use crate::services::{TenantPlane, WorkspaceConnectors as _, WorkspaceSecrets as _};

use super::{EVENT_REPLACE, STATE_HOST_HELD};

const DETAIL_REPLACES_REQUIRES_HOST: &str =
    "replaces is only valid when storing a custom_secret with a host";
const DETAIL_REPLACES_SAME_NAME: &str =
    "cannot replace a secret with the same name; use PUT or agentsfleet secrets update instead";

/// Validates an optional `replaces` target on create.
pub(super) fn parse_replaces(
    replaces: Option<&str>,
    name: &SecretName,
    body: &SecretBody,
    event: &'static str,
) -> Result<Option<SecretName>, Refusal> {
    let Some(raw) = replaces else {
        return Ok(None);
    };
    if body.kind() != Kind::CustomSecret || body.host().is_none() {
        return Err(Refusal::coded(
            INVALID_REQUEST,
            DETAIL_REPLACES_REQUIRES_HOST,
        ));
    }
    let old_name = SecretName::parse(raw).map_err(Refusal::at(event))?;
    if &old_name == name {
        return Err(Refusal::coded(INVALID_REQUEST, DETAIL_REPLACES_SAME_NAME));
    }
    Ok(Some(old_name))
}

#[derive(Deserialize)]
struct HostPeek<'a> {
    #[serde(default, borrow)]
    host: Option<Cow<'a, str>>,
    #[serde(default, borrow)]
    provider: Option<&'a RawValue>,
    #[serde(default, borrow)]
    webhook_secret: Option<&'a RawValue>,
}

/// Peeks a candidate canonical host from a `PUT` body without deserializing secret values.
pub(super) fn peek_custom_secret_host(data: &RawValue) -> Option<String> {
    let peek: HostPeek<'_> = serde_json::from_str(data.get()).ok()?;
    if peek.provider.is_some() || peek.webhook_secret.is_some() {
        return None;
    }
    af_egress::canonical_host(peek.host.as_deref()?)
}

/// Courtesy check refusing a sign-in host currently claimed by a connected app.
pub(super) async fn check_connected_app_host<D: TenantPlane>(
    services: &D,
    workspace: &Uuid7,
    host: &str,
    event: &'static str,
) -> Result<(), Refusal> {
    let Some(provider) = Registry::SHIPPED
        .declared()
        .find(|descriptor| descriptor.allowed_hosts().contains(&host))
        .and_then(|descriptor| Provider::parse(descriptor.name()))
    else {
        return Ok(());
    };
    let connected = services
        .connectors()
        .connection(workspace, provider)
        .await
        .map_err(Refusal::at(event))?;
    if connected.is_some() {
        let app = provider.display_name();
        return Err(Refusal::conflict_sentence(
            SECRET_HOST_TAKEN,
            format!("{host} is already signed in by {app}; disconnect {app} first"),
            STATE_HOST_HELD,
        ));
    }
    Ok(())
}

/// Courtesy check for `PUT`: preserves `404 UZ-VAULT-003` precedence for
/// nonexistent rows and non-`custom_secret` rows before refusing a host held by
/// a connected app.
pub(super) async fn check_put_connected_app_host<D: TenantPlane>(
    services: &D,
    workspace: &Uuid7,
    name: &SecretName,
    host: &str,
) -> Result<(), Refusal> {
    let Some(provider) = Registry::SHIPPED
        .declared()
        .find(|descriptor| descriptor.allowed_hosts().contains(&host))
        .and_then(|descriptor| Provider::parse(descriptor.name()))
    else {
        return Ok(());
    };
    let connected = services
        .connectors()
        .connection(workspace, provider)
        .await
        .map_err(Refusal::at(EVENT_REPLACE))?;
    if connected.is_none() {
        return Ok(());
    }
    let existing = services
        .secrets()
        .list(workspace)
        .await
        .map_err(Refusal::at(EVENT_REPLACE))?;
    let is_existing_custom = existing
        .iter()
        .any(|entry| entry.name == name.as_str() && entry.kind() == Some(Kind::CustomSecret));
    if !is_existing_custom {
        return Ok(());
    }
    let app = provider.display_name();
    Err(Refusal::conflict_sentence(
        SECRET_HOST_TAKEN,
        format!("{host} is already signed in by {app}; disconnect {app} first"),
        STATE_HOST_HELD,
    ))
}

/// Builds a 409 `UZ-VAULT-007` refusal after a `POST` unique-host conflict or missed `replaces`.
pub(super) async fn host_conflict_refusal<D: TenantPlane>(
    services: &D,
    workspace: &Uuid7,
    host: &str,
    event: &'static str,
) -> Refusal {
    match services.secrets().find_host_holder(workspace, host).await {
        Ok(Some(holder)) => Refusal::conflict_sentence(
            SECRET_HOST_TAKEN,
            format!(
                "secret '{holder}' already signs in to {host}; pass replaces: \"{holder}\" (or --replace {holder}) to replace it"
            ),
            STATE_HOST_HELD,
        ),
        Ok(None) => Refusal::conflict_sentence(
            SECRET_HOST_TAKEN,
            format!("no secret currently signs in to {host}; retry without replaces"),
            STATE_HOST_HELD,
        ),
        Err(fault) => Refusal::at(event)(fault),
    }
}

/// Builds a 409 `UZ-VAULT-007` refusal after a `PUT` unique-host conflict.
pub(super) async fn put_host_conflict_refusal<D: TenantPlane>(
    services: &D,
    workspace: &Uuid7,
    host: &str,
    event: &'static str,
) -> Refusal {
    match services.secrets().find_host_holder(workspace, host).await {
        Ok(Some(holder)) => Refusal::conflict_sentence(
            SECRET_HOST_TAKEN,
            format!(
                "secret '{holder}' already signs in to {host}; delete or update '{holder}' first"
            ),
            STATE_HOST_HELD,
        ),
        Ok(None) => Refusal::conflict_sentence(
            SECRET_HOST_TAKEN,
            format!("another secret briefly held {host}; retry the update"),
            STATE_HOST_HELD,
        ),
        Err(fault) => Refusal::at(event)(fault),
    }
}
