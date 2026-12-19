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
use af_secrets::{FIELD_HOST, FIELD_TOKEN, SignIn};
use afd_vault::{Kind, SecretName, Vault};
use serde_json::{Map, Value};

use crate::error::{Result, credential_missing, vault_data_invalid};

pub use self::connector::{Connector, Connectors, Descriptor, Exchange, Registry, Scope, Supply};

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

    /// Enforces the delivery-time precedence rule: when both a connected app
    /// (`mintable`) and a `custom_secret` claim the same canonical host, the
    /// connection wins, a warning is logged, and the colliding `custom_secret`
    /// is omitted (unless an enabled MCP server explicitly names it for MCP).
    pub fn omit_hosts_claimed_by_connections(&mut self, mcp_secret_names: &BTreeSet<&str>) {
        let claimed: BTreeSet<&str> = self
            .mintable
            .iter()
            .flat_map(|entry| entry.allowed_hosts.iter().map(Box::as_ref))
            .collect();
        if claimed.is_empty() {
            return;
        }
        let mut to_remove = Vec::new();
        for (name, value) in &self.secrets_map {
            let Some(host) = value
                .as_object()
                .and_then(|obj| obj.get(FIELD_HOST))
                .and_then(Value::as_str)
            else {
                continue;
            };
            if claimed.contains(host) {
                let secret_name = name.as_str();
                tracing::warn!(
                    event = "sign_in_host_collision",
                    secret_name,
                    host,
                    "connected app claims this host; connection takes precedence over custom_secret"
                );
                if !mcp_secret_names.contains(secret_name) {
                    to_remove.push(name.clone());
                }
            }
        }
        for name in to_remove {
            self.secrets_map.remove(&name);
        }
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
            let error_code = error_code::VAULT_DATA_INVALID.as_str();
            let reason = err.to_string();
            tracing::warn!(
                event = "scrub_secret_invalid_json",
                error_code,
                name,
                reason,
                "skipping non-JSON secret during scrubber assembly"
            );
            return;
        }
    };
    if opened.kind == Kind::CustomSecret {
        if stored.is_object() {
            declared.secrets_map.insert(name.to_owned(), stored);
        }
        return;
    }
    if let Err(err) = declared.route(
        name.to_owned(),
        opened.kind,
        stored,
        allow_hosted_mcp_token,
        connectors,
    ) {
        let error_code = err.code().as_str();
        let reason = err.to_string();
        tracing::warn!(
            event = "scrub_secret_skipped",
            error_code,
            name,
            reason,
            "skipping non-routable secret during scrubber assembly"
        );
    }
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
        match kind {
            Kind::CustomSecret => {
                let Some(fields) = stored.as_object() else {
                    return Err(vault_data_invalid());
                };
                SignIn::parse(fields).map_err(|_refused| vault_data_invalid())?;
                self.secrets_map.insert(name, stored);
            }
            Kind::Connection => {
                if let Some(connector) = connector::mintable(connectors, &stored) {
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
            Kind::PlatformKey
            | Kind::ProviderKey
            | Kind::CustomEndpoint
            | Kind::WebhookSecret
            | Kind::EncryptionKey => {}
        }
        Ok(())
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
    let code = error_code::AGENTSFLEET_CREDENTIAL_MISSING.as_str();
    let workspace = workspace_id.as_str();
    tracing::warn!(
        error_code = code,
        event = EVENT_CREDENTIAL_NOT_FOUND,
        workspace_id = workspace,
        name,
        "the fleet declared a credential this workspace does not hold"
    );
    credential_missing()
}

#[cfg(test)]
mod tests;
