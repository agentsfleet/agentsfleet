//! The credentials a fleet holds, routed by explicit vault `Kind`.
//!
//! `custom_secret` sign-ins (plus the narrow hosted-MCP `access_token`
//! exception) go to the run's static `secrets_map`, while mintable connectors
//! go to the on-demand `mintable` list.
//!
//! Non-deliverable kinds (`platform_key`, `provider_key`, `custom_endpoint`,
//! `webhook_secret`, `encryption_key`, and non-mintable/non-MCP `connection`
//! rows such as Slack or Pushover) are omitted cleanly on every path, including
//! approved grants.

pub mod connector;
mod inspect;
mod rotate;

pub use self::inspect::{CredentialInspection, inspect_on};
pub use self::rotate::{Rotated, rotate_refresh_token};

use std::collections::BTreeSet;

use af_core::error_code;
use af_core::id::Uuid7;
use af_secrets::{FIELD_TOKEN, SignIn};
use afd_vault::{Kind, SecretName, Vault};
use serde_json::{Map, Value};

use crate::error::{Result, credential_missing, vault_data_invalid};

pub use self::connector::{Connector, Connectors, Descriptor, Exchange, Registry, Supply};

const EVENT_CREDENTIAL_NOT_FOUND: &str = "credential_not_found";
const FIELD_ACCESS_TOKEN: &str = "access_token";

/// One credential the runner must mint rather than receive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mintable {
    /// The name the fleet declared it under.
    pub name: Box<str>,
    /// Which connector mints it, by the name the broker resolves.
    pub integration: Box<str>,
    /// Canonical destination API hosts permitted to receive minted tokens.
    pub allowed_hosts: Box<[Box<str>]>,
}

/// Every credential a fleet declared, routed into two disjoint channels.
#[derive(Clone, Default)]
pub struct Declared {
    secrets_map: Map<String, Value>,
    mintable: Vec<Mintable>,
}

impl Declared {
    /// The stored sign-in values for the execution policy.
    #[must_use]
    pub const fn secrets_map(&self) -> &Map<String, Value> {
        &self.secrets_map
    }

    /// The credentials the runner must mint on demand.
    #[must_use]
    pub fn mintable(&self) -> &[Mintable] {
        &self.mintable
    }
}

impl core::fmt::Debug for Declared {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Declared")
            .field("secrets_map", &self.secrets_map.keys().collect::<Vec<_>>())
            .field("mintable", &self.mintable)
            .finish()
    }
}

/// Resolve `names` in `workspace_id` and route each by its stored [`Kind`].
///
/// # Errors
/// Reports datastore errors, absent names, or malformed `custom_secret` sign-ins.
pub async fn declared(
    vault: &Vault,
    workspace_id: &Uuid7,
    names: &[&str],
    connectors: &dyn Connectors,
) -> Result<Declared> {
    declared_with_mcp(vault, workspace_id, names, &BTreeSet::new(), connectors).await
}

/// As [`declared`], with the narrow hosted-MCP `access_token` exception.
///
/// A `connection` row named in `hosted_mcp_allowed` (whose enabled MCP server's
/// endpoint equals its provider's `mcp_resource`) delivers ONLY its
/// `access_token` wrapped as `{"token": ...}` — never its `refresh_token`.
///
/// # Errors
/// As [`declared`].
pub async fn declared_with_mcp(
    vault: &Vault,
    workspace_id: &Uuid7,
    names: &[&str],
    hosted_mcp_allowed: &BTreeSet<&str>,
    connectors: &dyn Connectors,
) -> Result<Declared> {
    let valid: Vec<SecretName> = names
        .iter()
        .filter_map(|name| SecretName::parse(name).ok())
        .collect();
    let held = vault.load_many_with_kind(workspace_id, &valid).await?;
    names
        .iter()
        .try_fold(Declared::default(), |mut declared, name| {
            let opened = held.get(*name).ok_or_else(|| missing(workspace_id, name))?;
            let stored: Value = serde_json::from_slice(opened.bytes.expose())
                .map_err(|_shape| vault_data_invalid())?;
            declared.route(
                (*name).to_owned(),
                opened.kind,
                stored,
                hosted_mcp_allowed.contains(*name),
                connectors,
            )?;
            Ok(declared)
        })
}

/// Loads workspace-default credentials for a fleet run.
///
/// Skips rows that vanished concurrently or fail sign-in parsing (logging a
/// warning) so one deleted or corrupt secret never poison-pills every
/// unrestricted fleet in the workspace.
///
/// # Errors
/// Reports datastore or envelope-open failures.
pub async fn declared_workspace_defaults(
    vault: &Vault,
    workspace_id: &Uuid7,
    names: &[&str],
    hosted_mcp_allowed: &BTreeSet<&str>,
    connectors: &dyn Connectors,
) -> Result<Declared> {
    let valid: Vec<SecretName> = names
        .iter()
        .filter_map(|name| SecretName::parse(name).ok())
        .collect();
    let held = vault.load_many_with_kind(workspace_id, &valid).await?;
    let mut declared = Declared::default();
    for name in names {
        let Some(opened) = held.get(*name) else {
            let (event, error_code, message) = (
                &"workspace_secret_vanished",
                error_code::AGENTSFLEET_CREDENTIAL_MISSING.as_str(),
                format_args!("skipping workspace secret deleted during run assembly"),
            );
            tracing::warn!(message, event, error_code, name);
            continue;
        };
        let stored = match serde_json::from_slice::<Value>(opened.bytes.expose()) {
            Ok(stored) => stored,
            Err(err) => {
                let (reason, event, error_code, message) = (
                    err.to_string(),
                    &"workspace_secret_invalid_json",
                    error_code::VAULT_DATA_INVALID.as_str(),
                    format_args!("skipping non-JSON workspace secret during run assembly"),
                );
                tracing::warn!(message, event, error_code, name, reason);
                continue;
            }
        };
        if let Err(err) = declared.route(
            (*name).to_owned(),
            opened.kind,
            stored,
            hosted_mcp_allowed.contains(*name),
            connectors,
        ) {
            let (reason, event, error_code, message) = (
                err.to_string(),
                &"workspace_secret_unusable",
                err.code().as_str(),
                format_args!("skipping unusable workspace secret during run assembly"),
            );
            tracing::warn!(message, event, error_code, name, reason);
        }
    }
    Ok(declared)
}

/// Loads static secret objects for daemon-side scrubbing (`notify`, `message`,
/// `steer`, `schedule`, memory ingest).
///
/// Unlike [`declared_with_mcp`], rows that disappeared concurrently or could
/// not be placed are skipped rather than returning `AGENTSFLEET_CREDENTIAL_MISSING`,
/// so scrubbing never fails a turn because of a deleted or unplaceable row.
///
/// # Errors
/// Reports datastore or envelope-open failures.
pub async fn scrub_secrets(
    vault: &Vault,
    workspace_id: &Uuid7,
    names: &[&str],
    hosted_mcp_allowed: &BTreeSet<&str>,
    connectors: &dyn Connectors,
) -> Result<Map<String, Value>> {
    let valid: Vec<SecretName> = names
        .iter()
        .filter_map(|name| SecretName::parse(name).ok())
        .collect();
    let held = vault.load_many_with_kind(workspace_id, &valid).await?;
    let mut declared = Declared::default();
    for name in names {
        if let Some(opened) = held.get(*name) {
            route_scrub_entry(
                &mut declared,
                name,
                opened,
                hosted_mcp_allowed.contains(*name),
                connectors,
            );
        }
    }
    Ok(declared.secrets_map)
}

fn route_scrub_entry(
    declared: &mut Declared,
    name: &str,
    opened: &afd_vault::OpenedSecret,
    allow_hosted_mcp_token: bool,
    connectors: &dyn Connectors,
) {
    let stored = match serde_json::from_slice::<Value>(opened.bytes.expose()) {
        Ok(stored) => stored,
        Err(err) => {
            let (reason, event, error_code, message) = (
                err.to_string(),
                &"scrub_secret_invalid_json",
                error_code::VAULT_DATA_INVALID.as_str(),
                format_args!("skipping non-JSON secret during scrubber assembly"),
            );
            tracing::warn!(message, event, error_code, name, reason);
            return;
        }
    };
    if opened.kind == Kind::CustomSecret {
        if stored.is_object() {
            declared.secrets_map.insert(name.to_owned(), stored);
        }
        return;
    }
    declared.route_non_custom(
        name.to_owned(),
        opened.kind,
        &stored,
        allow_hosted_mcp_token,
        connectors,
    );
}

impl Declared {
    /// Routes one opened row by its explicit [`Kind`].
    pub(crate) fn route(
        &mut self,
        name: String,
        kind: Kind,
        stored: Value,
        allow_hosted_mcp_token: bool,
        connectors: &dyn Connectors,
    ) -> Result<()> {
        if kind == Kind::CustomSecret {
            let Some(fields) = stored.as_object() else {
                return Err(vault_data_invalid());
            };
            SignIn::parse(fields).map_err(|_refused| vault_data_invalid())?;
            self.secrets_map.insert(name, stored);
            return Ok(());
        }
        self.route_non_custom(name, kind, &stored, allow_hosted_mcp_token, connectors);
        Ok(())
    }

    fn route_non_custom(
        &mut self,
        name: String,
        kind: Kind,
        stored: &Value,
        allow_hosted_mcp_token: bool,
        connectors: &dyn Connectors,
    ) {
        if kind == Kind::Connection {
            if let Some(connector) = connector::mintable(connectors, stored) {
                self.mintable.push(Mintable {
                    name: name.into_boxed_str(),
                    integration: connector.name().into(),
                    allowed_hosts: connector
                        .allowed_hosts()
                        .iter()
                        .map(|host| (*host).into())
                        .collect(),
                });
            } else if allow_hosted_mcp_token
                && let Some(token) = stored
                    .as_object()
                    .and_then(|obj| obj.get(FIELD_ACCESS_TOKEN))
                    .and_then(Value::as_str)
                    .filter(|token| !token.is_empty())
            {
                let mut narrow = Map::new();
                narrow.insert(FIELD_TOKEN.to_owned(), Value::String(token.to_owned()));
                self.secrets_map.insert(name, Value::Object(narrow));
            }
        }
    }
}

#[cfg(any(test, feature = "test-util"))]
impl Declared {
    /// Builds a `Declared` directly for policy tests without a vault.
    pub fn with_parts<'a>(
        stored: impl IntoIterator<Item = (&'a str, Value)>,
        mintable: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Self {
        Self {
            secrets_map: stored
                .into_iter()
                .map(|(name, value)| (name.to_owned(), value))
                .collect(),
            mintable: mintable
                .into_iter()
                .map(|(name, integration)| Mintable {
                    name: name.into(),
                    integration: integration.into(),
                    allowed_hosts: Registry::SHIPPED
                        .resolve(integration)
                        .map_or(&[][..], Connector::allowed_hosts)
                        .iter()
                        .map(|host| (*host).into())
                        .collect(),
                })
                .collect(),
        }
    }
}

fn missing(workspace_id: &Uuid7, name: &str) -> crate::Error {
    let (error_code, event, workspace_id, message) = (
        error_code::AGENTSFLEET_CREDENTIAL_MISSING.as_str(),
        &EVENT_CREDENTIAL_NOT_FOUND,
        workspace_id.as_str(),
        format_args!("the fleet declared a credential this workspace does not hold"),
    );
    tracing::warn!(message, error_code, event, workspace_id, name);
    credential_missing()
}

#[cfg(test)]
mod tests;
