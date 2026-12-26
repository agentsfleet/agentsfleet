//! The GitHub App half of the mint: an App JWT exchanged for an installation
//! token sized to the run's execution mode (`Full` vs `ReadOnly`).
//!
//! # Two REST calls, written here
//!
//! The App JWT — `iss`, `iat`, `exp`, the RS256 signature — is one
//! `jsonwebtoken::encode`, and the two calls are plain requests over the
//! broker's shared `reqwest` client ([`api`]). Reading the installation first
//! anchors verification against the installation's actual authorized scopes and
//! lets read-only runs downgrade every readable permission to `read`.
//!
//! # Why the RESPONSE is read through an open map
//!
//! A typed permission model with a field per permission would silently DROP any
//! permission GitHub granted that the struct does not name. Reading into an
//! open `BTreeMap<String, Permission>` keeps every granted permission visible,
//! and any unmodelled level arrives as [`Permission::Unknown`] (ordered above
//! `Admin`) so it is always refused.

use std::collections::BTreeMap;
use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};
use serde_json::Value;

mod api;
mod exchange;
mod request;

pub use self::exchange::{Exchange, INSTALLATION_TOKEN_TTL, mint};
pub use self::request::{Installed, TokenRequest};

/// The one permission GitHub attaches to every installation token unasked,
/// always at read. [`Granted::verify`] admits it and no other stranger.
const AMBIENT_READ: &str = "metadata";
/// The permission to add or change a workflow file.
const WORKFLOWS: &str = "workflows";

/// Run-mode permission ceiling for a GitHub App installation token.
///
/// Derived from run execution mode rather than per-fleet approval:
/// - [`Self::Full`] mints the full scope the workspace authorized when
///   connecting the GitHub App across all installed repositories.
/// - [`Self::ReadOnly`] downgrades every readable installation permission to
///   `read`, enforcing read-only subagents and read-only durable-task
///   inspections at the token boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GithubAccess {
    /// Full authorized scope of the workspace's GitHub App installation.
    Full,
    /// Read-only projection of the installation's authorized permissions.
    ReadOnly,
}

/// How far one permission reaches.
///
/// Ordered, and that ordering is the whole check: "granted more than held" is
/// `granted > held`, a comparison the compiler derives. [`Self::Unknown`] is
/// last so any unrecognised level sorts above `Admin` and is refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Permission {
    /// Fetch, and nothing more.
    Read,
    /// Modify resources within the installation's scope.
    Write,
    /// Administrative reach, when the workspace's installation holds it.
    Admin,
    /// A level this daemon does not model; always refused.
    #[serde(other)]
    Unknown,
}

/// What GitHub actually minted.
///
/// Manual `Debug` redacts `token` so installation tokens never leak into logs.
#[derive(Deserialize)]
pub struct Granted {
    /// The installation token itself, zeroized on drop.
    #[serde(deserialize_with = "deserialize_zeroizing")]
    pub token: zeroize::Zeroizing<String>,
    /// When it stops working, as GitHub spells it (RFC 3339).
    pub expires_at: Option<String>,
    /// Every permission granted, INCLUDING ones this daemon does not model.
    #[serde(default)]
    permissions: BTreeMap<String, Permission>,
    /// Optional repositories array GitHub may omit when granting all installed repos.
    #[serde(default)]
    repositories: Option<Vec<Value>>,
}

impl std::fmt::Debug for Granted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Granted")
            .field("token", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .field("permissions", &self.permissions)
            .field(
                "repositories_count",
                &self.repositories.as_ref().map(Vec::len),
            )
            .finish()
    }
}

fn deserialize_zeroizing<'de, D>(deserializer: D) -> Result<zeroize::Zeroizing<String>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    String::deserialize(deserializer).map(zeroize::Zeroizing::new)
}

/// Why a minted token was refused after the exchange.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Overreach {
    /// The token carries a permission or level beyond the installation or run mode.
    Permissions,
    /// The response described no permissions at all.
    Unstated,
}

impl Granted {
    /// Verifies that the minted token stays within `installed` and `access`:
    ///
    /// - `permissions` must be non-empty.
    /// - No permission may carry [`Permission::Unknown`].
    /// - Every granted permission must either be ambient `metadata: read` or
    ///   at-or-below the level held by `installed`.
    /// - When `access` is [`GithubAccess::ReadOnly`], every granted permission
    ///   must be [`Permission::Read`].
    ///
    /// # Errors
    /// Refuses tokens with empty, unknown, installation-exceeding, or writable
    /// (in `ReadOnly` mode) permissions.
    pub fn verify(&self, access: GithubAccess, installed: &Installed) -> Result<(), Overreach> {
        if self.permissions.is_empty() {
            return Err(Overreach::Unstated);
        }
        let valid = self.permissions.iter().all(|(name, granted)| {
            if *granted == Permission::Unknown {
                return false;
            }
            if access == GithubAccess::ReadOnly && *granted != Permission::Read {
                return false;
            }
            (name == AMBIENT_READ && *granted == Permission::Read)
                || installed
                    .permissions()
                    .get(name)
                    .is_some_and(|held| *held != Permission::Unknown && *granted <= *held)
        });
        if valid {
            Ok(())
        } else {
            Err(Overreach::Permissions)
        }
    }
}

#[cfg(test)]
mod tests;

/// The handle field that names which installation to mint for.
const FIELD_INSTALLATION_ID: &str = "installation_id";

/// The installation a stored GitHub handle names, if it names one readably.
#[must_use]
pub fn installation(handle: &Value) -> Option<u64> {
    handle
        .as_object()
        .and_then(|fields| fields.get(FIELD_INSTALLATION_ID))
        .and_then(installation_id)
}

fn installation_id(stored: &Value) -> Option<u64> {
    match stored {
        Value::Number(number) => number
            .as_u64()
            .and_then(NonZeroU64::new)
            .map(NonZeroU64::get),
        Value::String(text) => text.parse::<NonZeroU64>().ok().map(NonZeroU64::get),
        _not_an_id @ (Value::Null | Value::Bool(_) | Value::Array(_) | Value::Object(_)) => None,
    }
}
