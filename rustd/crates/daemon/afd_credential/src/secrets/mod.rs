//! The credentials a fleet holds, split by how the runner will get them.
//!
//! A fleet's approved grants carry a list of credential NAMES. This resolves
//! each to the vault object behind it and then splits the set in two: a static
//! credential ships its stored value in `secrets_map`, where the runner's tool
//! bridge reads it as `${secrets.<name>.<field>}`; an on-demand one ships as an
//! id and a name only, and the runner comes back to the broker for a
//! short-lived token.
//!
//! # The split is a TYPE, which is what makes the invariant hold
//!
//! `runBilling` resolves every credential into one list and the run body then
//! walks it, calling `mintableId` per entry and appending to one of two
//! builders. Nothing stops a future edit from appending a mintable handle to
//! both, and Invariant 1 — a stored App config never reaches the child — is
//! held by that walk being written correctly.
//!
//! Here the walk produces a [`Declared`] with two fields, and it is the only
//! thing that can produce one. A credential lands in exactly one of them
//! because a single `match` decides which, and neither field is constructible
//! from outside this module. The invariant is not enforced by review of the
//! caller; there is no caller that could break it.
//!
//! # What a mintable entry deliberately does not carry
//!
//! Its handle. Not a redacted handle, not the fields the broker will need — the
//! name and the id, and the broker re-reads the vault itself when the runner
//! asks. That is why [`Mintable`] has two fields and no third.

pub mod connector;
mod inspect;
mod rotate;

pub use self::inspect::{CredentialInspection, inspect_on};
pub use self::rotate::{Rotated, rotate_refresh_token};

use af_core::error_code;
use af_core::id::Uuid7;
use serde_json::{Map, Value};

use crate::error::{Result, credential_missing, vault_data_invalid};
use afd_vault::{SecretName, Vault};

pub use self::connector::{Connector, Connectors, Descriptor, Exchange, Registry, Supply};

/// A fleet declared a credential the vault does not hold.
const EVENT_CREDENTIAL_NOT_FOUND: &str = "credential_not_found";

/// One credential the runner must mint rather than receive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mintable {
    /// The name the fleet declared it under.
    pub name: Box<str>,
    /// Which connector mints it, by the name the broker resolves.
    ///
    /// The connector's NAME rather than a handle to the connector itself: this
    /// value is what travels on the execution policy, and the broker resolves
    /// it again through its own registry when the runner asks. A borrowed
    /// `&dyn Connector` would tie the whole run to the registry's lifetime
    /// for a string it is about to serialize.
    pub integration: Box<str>,
    /// Canonical destination API hosts permitted to receive minted tokens.
    pub allowed_hosts: Box<[Box<str>]>,
}

/// Every credential a fleet declared, routed.
///
/// The two fields are disjoint by construction — see the module note. Order in
/// both follows the DECLARED order rather than the order Postgres returned the
/// rows in, because a fleet author reading a run should see their own list
/// back.
#[derive(Clone, Default)]
pub struct Declared {
    /// Credentials whose stored value ships to the runner.
    ///
    /// A `serde_json::Map`, which this workspace takes with `preserve_order`,
    /// so this is an insertion-ordered map rather than an alphabetised one.
    ///
    /// # This holds live tenant credentials
    ///
    /// It is the one value in the run that does, and it is why [`Declared`]
    /// has a hand-written [`Debug`]. The stored objects are not wiped on drop
    /// the way a provider key is — they are bound for the wire, and a
    /// `serde_json::Value` tree has nowhere to put a destructor — so what is
    /// defended here is the realistic leak: one `tracing` field spelled
    /// `?declared` putting every tenant credential into a log stream.
    secrets_map: Map<String, Value>,
    /// Credentials the runner comes back for, as an id and a name.
    mintable: Vec<Mintable>,
}

impl Declared {
    /// The stored values, for the execution policy.
    #[must_use]
    pub const fn secrets_map(&self) -> &Map<String, Value> {
        &self.secrets_map
    }

    /// Limit a hosted MCP grant to the bearer the runner may present. Its refresh
    /// credential and OAuth metadata belong only to the daemon.
    pub fn keep_access_token(&mut self, name: &str) {
        if let Some(Value::Object(fields)) = self.secrets_map.get_mut(name) {
            fields.retain(|key, value| key == "access_token" && value.is_string());
        }
    }

    /// The credentials the runner must mint.
    #[must_use]
    pub fn mintable(&self) -> &[Mintable] {
        &self.mintable
    }
}

/// Renders the shape, never the credentials.
///
/// The mintable half renders in full — a name and a connector id are not
/// secret, and they are what an operator debugging a mint needs to see. The map
/// renders as its NAMES and a count, because the names are the fleet's own
/// declarations and the values under them are the tenant's secrets.
impl core::fmt::Debug for Declared {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Declared")
            .field("secrets_map", &self.secrets_map.keys().collect::<Vec<_>>())
            .field("mintable", &self.mintable)
            .finish()
    }
}

/// Resolve `names` in `workspace_id` and route each to its channel.
///
/// ONE vault read for the whole set. A per-name loop would cost a round
/// trip per declared credential, which for a fleet declaring six is six
/// times the latency for a set the statement can fetch at once.
///
/// # Errors
/// Reports a datastore that would not answer, a declared name the vault
/// does not hold, and a stored body that is not a JSON object. All three
/// end the event: a fleet must never run with a credential it declared and
/// cannot read, because the tool that needs it will fail mid-run instead —
/// after the work has been billed.
pub async fn declared(
    vault: &Vault,
    workspace_id: &Uuid7,
    names: &[&str],
    connectors: &dyn Connectors,
) -> Result<Declared> {
    // A name the vault would refuse is one it cannot hold: dropped here, it is
    // reported below as missing, which fails the event closed. So is the
    // workspace's checkpoint key: its row is in the tenant's vault, but it
    // seals the workspace's checkpoints and is never a fleet's credential.
    let valid: Vec<SecretName> = names
        .iter()
        .filter(|name| **name != afd_vault::CHECKPOINT_KEY_NAME)
        .filter_map(|name| SecretName::parse(name).ok())
        .collect();
    let held = vault.load_many(workspace_id, &valid).await?;
    names
        .iter()
        .try_fold(Declared::default(), |mut declared, name| {
            let body = held
                .get(*name)
                .ok_or_else(|| missing(workspace_id, name))?
                .expose();
            let stored: Value =
                serde_json::from_slice(body).map_err(|_shape| vault_data_invalid())?;
            declared.route((*name).to_owned(), stored, connectors)?;
            Ok(declared)
        })
}

impl Declared {
    /// Send one resolved credential to whichever channel carries it.
    ///
    /// The single branch the module note is about: a credential reaches
    /// exactly one field because exactly one arm runs, and a mintable one's
    /// stored handle is DROPPED here rather than carried forward — which is
    /// Invariant 1 as an ownership fact rather than as a rule about what to
    /// append where.
    fn route(&mut self, name: String, stored: Value, connectors: &dyn Connectors) -> Result<()> {
        if let Some(connector) = connector::mintable(connectors, &stored) {
            // `stored` is not moved into anything here: the handle is dropped
            // at the end of this branch, which is Invariant 1.
            self.mintable.push(Mintable {
                name: name.into_boxed_str(),
                integration: connector.name().into(),
                allowed_hosts: connector
                    .allowed_hosts()
                    .iter()
                    .map(|host| (*host).into())
                    .collect(),
            });
        } else {
            // A stored value the tool bridge addresses by field, so it has to
            // be an object. `parseSecretJson` applies the same gate, and it is
            // the gate that keeps `${secrets.name.field}` from resolving
            // against a bare string.
            if !stored.is_object() {
                return Err(vault_data_invalid());
            }
            self.secrets_map.insert(name, stored);
        }
        Ok(())
    }
}

// M-TEST-UTIL, not `cfg(test)`: `afd_gate`'s policy suite is the caller.
#[cfg(any(test, feature = "test-util"))]
impl Declared {
    /// The two halves the routing above would have split, handed to a policy
    /// test that has no vault to route through.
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

/// Reports a declared credential the vault does not hold.
fn missing(workspace_id: &Uuid7, name: &str) -> crate::Error {
    let code = error_code::AGENTSFLEET_CREDENTIAL_MISSING.as_str();
    let workspace = workspace_id.as_str();
    {
        let (error_code, event, workspace_id, message) = (
            &code,
            &EVENT_CREDENTIAL_NOT_FOUND,
            &workspace,
            format_args!("the fleet declared a credential this workspace does not hold"),
        );
        tracing::warn!(message, error_code, event, workspace_id, name);
    };
    credential_missing()
}

#[cfg(test)]
mod tests;
