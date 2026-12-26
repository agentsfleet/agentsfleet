//! What a sandbox's network reaches: the egress policy the daemon assigned
//! this runner, made concrete for one run.
//!
//! Every sandbox has a network of its own, never the host's. `allow_all`
//! joins it to the host by one link whose host-side rules admit every public
//! address and drop each reserved range. `deny_all_egress`, and the
//! fail-closed answer to a missing assignment, leaves it nothing but
//! loopback. `allow_list_egress` joins it by that link with host-side rules
//! that admit only the addresses of an [`Allowlist`] (`afr_firewall`, Linux).
//! Under the last two the sandbox resolves no name itself: the allowlist's
//! names reach it as a rendered `/etc/hosts`, and its `/etc/resolv.conf`
//! names no server.

use std::collections::{HashMap, HashSet};
use std::iter;
use std::net::Ipv4Addr;

use crate::error::Result;

/// The sandbox's resolver file: no server, so a name outside the allowlist
/// fails at once and no query leaves to tunnel data through.
pub const RESOLV_CONF: &str =
    "# agentsfleet: names resolve through /etc/hosts alone; no resolver.\n";
/// The loopback names every hosts file starts with: a binary that resolves
/// `localhost` through `/etc/hosts` alone still finds it.
const HOSTS_PREAMBLE: &str = "127.0.0.1 localhost\n::1 localhost\n";

/// What one run's sandbox can reach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Network<'a> {
    /// Every public address, through the host: each reserved range is
    /// dropped on the way.
    Host,
    /// Nothing beyond loopback.
    Isolated,
    /// The addresses of the allowlist, through rules on the host.
    Allowed(&'a Allowlist),
}

impl Network<'_> {
    /// Its kind, the allowlist's addresses left out.
    #[must_use]
    pub const fn kind(&self) -> NetworkKind {
        match self {
            Self::Host => NetworkKind::Host,
            Self::Isolated => NetworkKind::Isolated,
            Self::Allowed(_) => NetworkKind::Allowed,
        }
    }
}

/// What kind of [`Network`] a sandbox is built for.
///
/// Every engine fixes the kind when it builds, its namespace and any host-side link chosen then, so
/// a later plan may change an allowlist's addresses but never the kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NetworkKind {
    /// Every public address.
    Host,
    /// Nothing beyond loopback.
    Isolated,
    /// An allowlist's addresses.
    Allowed,
}

/// One run's egress allowlist, resolved at bind: each name and the IPv4
/// addresses it resolved to, names in the order they were merged.
///
/// Each name's addresses are kept sorted and once each, so two resolutions
/// that answered the same addresses in a rotated order are the same
/// allowlist. Its names and its distinct addresses are read once, when it is
/// made: everything else here is derived from `entries`, so two allowlists
/// with equal entries are equal.
///
/// The default admits nothing: no name, no address.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Allowlist {
    entries: Vec<(String, Ipv4Addr)>,
    /// Each name once, in the order merged.
    names: Vec<String>,
    /// Each address once, in the order first seen: the host-side set.
    addresses: Vec<Ipv4Addr>,
}

impl Allowlist {
    /// The allowlist of `entries`: each a name and one address it resolved
    /// to. A name with several addresses appears once per address.
    ///
    /// # Errors
    /// Refuses hostnames that are not valid ASCII DNS names (rejecting NULs,
    /// whitespace, comments, or control bytes that could corrupt `/etc/hosts`).
    pub fn new(mut entries: Vec<(String, Ipv4Addr)>) -> Result<Self> {
        let mut first_seen: HashMap<String, usize> = HashMap::new();
        for (name, _address) in &entries {
            if !is_valid_hostname(name) {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "allowlist hostname must be a valid ASCII DNS name",
                )
                .into());
            }
            let next = first_seen.len();
            first_seen.entry(name.clone()).or_insert(next);
        }
        entries.sort_by_key(|(name, address)| (first_seen.get(name).copied(), *address));
        entries.dedup();
        let mut seen = HashSet::with_capacity(entries.len());
        let addresses: Vec<Ipv4Addr> = entries
            .iter()
            .map(|(_name, address)| *address)
            .filter(|address| seen.insert(*address))
            .collect();
        let mut names: Vec<(String, usize)> = first_seen.into_iter().collect();
        names.sort_unstable_by_key(|(_name, order)| *order);
        Ok(Self {
            entries,
            names: names.into_iter().map(|(name, _order)| name).collect(),
            addresses,
        })
    }

    /// How many names it admits, each counted once however many addresses
    /// it resolved to: what a log line may say of it.
    #[must_use]
    pub const fn hosts(&self) -> usize {
        self.names.len()
    }

    /// Each name it admits once, in the order merged: what a sandbox built to
    /// it is held under, whatever addresses the names resolve to next.
    #[must_use]
    pub fn names(&self) -> &[String] {
        &self.names
    }

    /// Every distinct address, in first-seen order: the host-side set.
    #[must_use]
    pub fn addresses(&self) -> &[Ipv4Addr] {
        &self.addresses
    }

    /// The sandbox's `/etc/hosts`: loopback, then one `address name` line per
    /// entry.
    #[must_use]
    pub fn hosts_file(&self) -> String {
        iter::once(HOSTS_PREAMBLE.to_owned())
            .chain(
                self.entries
                    .iter()
                    .map(|(name, address)| format!("{address} {name}\n")),
            )
            .collect()
    }
}

/// The longest host name the internet's name standard allows.
// not a limit: a longer one is no host name
const HOST_NAME_MAX_BYTES: usize = 253;
/// The longest part of one between two dots.
// not a limit: a longer one is no host name
const HOST_LABEL_MAX_BYTES: usize = 63;

/// Validates a strict ASCII DNS hostname (no NUL, whitespace, comments, or control bytes).
fn is_valid_hostname(name: &str) -> bool {
    if name.is_empty() || name.len() > HOST_NAME_MAX_BYTES {
        return false;
    }
    name.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= HOST_LABEL_MAX_BYTES
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    })
}

#[cfg(test)]
mod tests;
