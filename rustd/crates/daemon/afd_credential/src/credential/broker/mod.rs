//! The cache in front of the mints, and the single-flight in front of the
//! cache.
//!
//! # `moka` is both, in one call
//!
//! [`moka::future::Cache`]'s entry API caches and single-flights at once:
//! exactly one caller per key resolves the init future and the rest park on
//! it. That is not a convenience. Two cold misses on a ROTATING refresh
//! provider both post the same refresh token, and a provider with reuse
//! detection revokes the whole token family — the tenant's connection dies for
//! everyone. `or_try_insert_with` is the guarantee that case needs, without a
//! hand-rolled in-flight set's poll loop, timeout, or residual-key cleanup a
//! minter that died mid-flight leaves behind.
//!
//! `try` is the load-bearing half: a REFUSAL is handed to every waiter and
//! cached by nobody. A cache that stored failures would turn one bad minute at
//! a vendor into a minute of refusals for every fleet on the same key.
//!
//! # What makes two mints the same entry
//!
//! The workspace, the connector, and a digest over the handle's identity and
//! (for GitHub App mints) the run's [`GithubAccess`] mode. Every component is
//! load-bearing:
//!
//! - **The GitHub run mode.** Two runs in ONE workspace minting from the same
//!   installation agree on everything else, so without it a read-only subagent
//!   would be served the full-permission token a normal run cached — silently
//!   undoing the narrowing `TokenRequest` performed.
//! - **The handle identity, minus the credential fields it rotates.** An
//!   ordinary refresh rotation must stay a cache HIT; a reconnect must be a
//!   miss, which the connect callbacks guarantee by stamping a fresh
//!   `connected_at_ms` on every stored handle.
//!
//! The digest is SHA-256 over the canonical JSON of those two things.

use std::collections::BTreeMap;
use std::sync::Arc;

use af_core::id::Uuid7;
use jiff::Timestamp;
use moka::future::Cache;
use serde::Serialize;
use serde_json::Value;

use self::cache::{Cached, PerToken, Refused};
pub use self::vendors::{Exchanger, Lifetimes, Vendors};
use crate::credential::github::GithubAccess;
use crate::credential::outcome::{Minted, Outcome, Retry};
use crate::secrets::connector::{Connector, Connectors, Exchange, FIELD_INTEGRATION};

/// How many live tokens the process holds when nothing configures it.
///
/// A bound on memory — `moka` evicts least-recently used beyond it, and an
/// evicted entry costs one re-mint.
// limit: AU08
pub const MAX_CACHED_TOKENS: u64 = 8192;

/// The vault-handle fields that change on an ordinary rotation.
///
/// Excluded from the cache identity, which is what makes a rotation a HIT: the
/// handle after a refresh names the same installation as the handle before it.
/// A RECONNECT changes something else — the connect callbacks stamp
/// `connected_at_ms` — and correctly misses.
///
/// These are the stored handle's own keys, written by `afd_connector`'s grant
/// parser; a stored blob keeps its spelling, so `expires_at_ms` stays here.
const ROTATING_FIELDS: [&str; 3] = [
    af_core::credential::FIELD_REFRESH_TOKEN,
    "access_token",
    "expires_at_ms",
];

/// What one runner is asking for.
#[derive(Debug, Clone, Copy)]
pub struct Ask<'a> {
    /// The workspace the run resolved to. Never taken from the wire.
    pub workspace_id: &'a Uuid7,
    /// The stored handle, as the vault holds it.
    pub handle: &'a Value,
    /// Run-mode GitHub permission ceiling (`Full` for normal runs, `ReadOnly`
    /// for read-only subagents and read-only durable-task inspections).
    pub github_access: GithubAccess,
    /// The instant every expiry decision is measured from.
    pub now: Timestamp,
}

/// What makes two asks the same cache entry.
///
/// `Debug` is derived and safe: the digest is a digest, and a workspace id and
/// a connector name are not secrets. Nothing here is the credential.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct Key {
    /// Invariant 2: no entry is reachable from another tenant's ask.
    workspace_id: Uuid7,
    /// Which connector minted it.
    connector: Box<str>,
    /// The handle identity and the binding, digested together.
    scope: [u8; 32],
}

/// The two things a digest is taken over, as one serialisable value.
///
/// A struct rather than two hashes concatenated, so the encoding is JSON's and
/// there is no boundary rule of ours to get wrong.
#[derive(Serialize)]
struct Scope<'a> {
    /// The handle's stable fields, in key order — `BTreeMap`, so the parser's
    /// insertion order cannot change the digest.
    ///
    /// Nested objects keep whatever order they were parsed in, which can only
    /// SPLIT one entry into two. That costs a re-mint and never serves the
    /// wrong token, which is the direction every fallback here takes.
    identity: BTreeMap<&'a str, &'a Value>,
    /// Run-mode permission ceiling for GitHub App mints; `None` for other connectors.
    github_access: Option<GithubAccess>,
}

/// The on-demand credential broker.
#[derive(Debug)]
pub struct Broker {
    /// Cache and single-flight, in one structure.
    cache: Cache<Key, Cached>,
    /// The connector set this broker resolves handles through. Injected, so a
    /// test's registry and the shipped one are the same kind of thing.
    connectors: Arc<dyn Connectors>,
    /// What actually performs an exchange.
    vendors: Arc<dyn Exchanger>,
}

impl Broker {
    /// A broker over `connectors`, minting through `vendors`.
    #[must_use]
    pub fn new(connectors: Arc<dyn Connectors>, vendors: Arc<dyn Exchanger>) -> Self {
        Self::holding(connectors, vendors, MAX_CACHED_TOKENS)
    }

    /// [`Self::new`], holding at most `capacity` live tokens.
    #[must_use]
    pub fn holding(
        connectors: Arc<dyn Connectors>,
        vendors: Arc<dyn Exchanger>,
        capacity: u64,
    ) -> Self {
        Self {
            cache: Cache::builder()
                .max_capacity(capacity)
                .expire_after(PerToken)
                .build(),
            connectors,
            vendors,
        }
    }

    /// The connector set this broker resolves every handle through.
    ///
    /// A check that must agree with the broker about which connector a handle
    /// names reads this one, not a registry of its own: two sets could differ,
    /// and a connector only one of them carries would mint unchecked.
    #[must_use]
    pub fn connectors(&self) -> &dyn Connectors {
        &*self.connectors
    }

    /// Resolves one ask to a credential.
    ///
    /// A cache hit answers without an exchange and reports no rotation — it
    /// performed none. A miss mints exactly once per key however many callers
    /// arrive at once, and the ROTATED refresh token, when there is one, is
    /// handed to that one caller alone: it is the caller whose exchange
    /// consumed the old value, and the only one that may write the replacement
    /// back.
    pub async fn mint(&self, ask: Ask<'_>) -> Outcome {
        let (connector, key) = match self.keyed(&ask) {
            Ok(keyed) => keyed,
            Err(refused) => return refused,
        };

        if let Some(cached) = self.cache.get(&key).await {
            if cached.is_live(ask.now) {
                return Outcome::Ok(Minted {
                    token: cached.token,
                    expires_at: cached.expires_at,
                    // A hit performed no exchange, so it rotated nothing.
                    rotated_refresh_token: None,
                    edits_workflows: cached.edits_workflows,
                });
            }
            // Evict only if the entry is still stale under Moka's per-key lock so
            // concurrent callers never invalidate a fresh replacement inserted by
            // a winning peer.
            self.cache
                .entry_by_ref(&key)
                .and_compute_with(|entry| {
                    let op = match entry {
                        Some(held) if !held.value().is_live(ask.now) => {
                            moka::ops::compute::Op::Remove
                        }
                        _ => moka::ops::compute::Op::Nop,
                    };
                    std::future::ready(op)
                })
                .await;
        }

        // Single-flight through `try_get_with`: concurrent misses (including
        // refusals) coalesce into one upstream exchange, refusals are never
        // cached, and any rotated refresh token is captured locally so only the
        // leader receives it and `Cached` never holds refresh secrets.
        let mut rotated = None;
        let result = self
            .cache
            .try_get_with(key, async {
                match self.vendors.exchange(connector, ask).await {
                    Outcome::Ok(minted) => {
                        let (cached, rotation) = Cached::from_minted(minted, ask.now);
                        rotated = rotation;
                        Ok(cached)
                    }
                    Outcome::ReconnectRequired => Err(Refused::Reconnect),
                    Outcome::MintFailed(retry) => Err(Refused::Failed(retry)),
                    Outcome::UnknownIntegration => Err(Refused::Unknown),
                    Outcome::Unconfigured => Err(Refused::Unconfigured),
                }
            })
            .await;

        match result {
            Ok(cached) => Outcome::Ok(Minted {
                token: cached.token,
                expires_at: cached.expires_at,
                rotated_refresh_token: rotated,
                edits_workflows: cached.edits_workflows,
            }),
            Err(refused) => (*refused).into(),
        }
    }

    /// Drops the token held for `ask`, so the next mint asks the vendor again: a
    /// token keeps the permissions it was made with, and a person may have
    /// changed them since.
    pub async fn forget(&self, ask: &Ask<'_>) {
        if let Ok((_connector, key)) = self.keyed(ask) {
            self.cache.invalidate(&key).await;
        }
    }

    /// The connector an ask names, and the cache entry it reads and writes.
    ///
    /// A handle naming no connector is an unknown integration. One that would
    /// not serialise is refused for good, since no entry can stand for it.
    fn keyed(&self, ask: &Ask<'_>) -> Result<(&dyn Connector, Key), Outcome> {
        let connector = self
            .resolve(ask.handle)
            .ok_or(Outcome::UnknownIntegration)?;
        let key = Key::of(ask, connector).ok_or(Outcome::MintFailed(Retry::Permanent))?;
        Ok((connector, key))
    }

    fn resolve(&self, handle: &Value) -> Option<&dyn Connector> {
        let name = handle.get(FIELD_INTEGRATION)?.as_str()?;
        self.connectors.resolve(name)
    }
}

impl Key {
    /// The entry `ask` reads and writes.
    ///
    /// `None` only when the handle cannot be serialised at all, which a value
    /// that came out of `serde_json` cannot be — it is refused rather than
    /// collapsed into a shared key, because every ask that failed to digest
    /// would otherwise share one cache entry.
    fn of(ask: &Ask<'_>, connector: &dyn Connector) -> Option<Self> {
        let identity = ask.handle.as_object().map_or_default(|handle| {
            handle
                .iter()
                .filter(|(field, _)| !ROTATING_FIELDS.contains(&field.as_str()))
                .map(|(field, value)| (field.as_str(), value))
                .collect()
        });
        let scope = Scope {
            identity,
            github_access: matches!(connector.exchange(), Exchange::GithubApp)
                .then_some(ask.github_access),
        };
        let canonical = serde_json::to_vec(&scope).ok()?;
        Some(Self {
            workspace_id: ask.workspace_id.clone(),
            connector: connector.name().into(),
            scope: af_crypto::digest::sha256(&canonical),
        })
    }
}

mod cache;
mod vendors;

#[cfg(test)]
mod tests;
