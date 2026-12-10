//! What a run's sandbox reaches: the egress the daemon assigned this
//! runner, made concrete for one run when it binds.
//!
//! `allow_all` reaches every public address and `deny_all_egress` reaches
//! nothing. `allow_list_egress` reaches the operator's registry baseline, or
//! [`PACKAGE_MANAGER_DOMAINS`] when the operator named none, plus the hosts the
//! fleet's `network.allow` names. Each host is resolved to its IPv4 addresses
//! here, with the host's resolver, before the sandbox is built: the sandbox
//! resolves nothing itself. A host the fleet names may not resolve to an
//! address `af_core::net` blocks (loopback, private, the tailnet's shared
//! range, link-local and the cloud metadata service, reserved), the
//! predicate `http_request` and the daemon's endpoint check refuse by too; a
//! registry host is the operator's to point at its own mirror, so it is not
//! held to it. The inference endpoint is never in the set: models are called
//! from the supervisor, outside every sandbox.

use std::borrow::Cow;
use std::collections::HashSet;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use af_egress::{Resolve, allowlist_host, unblocked};
use af_wire::policy::{HttpEgress, NetworkPolicy as FleetNetwork, PACKAGE_MANAGER_DOMAINS};
use af_wire::runner::{AssignedPolicy, NetworkPolicy};
use afr_engine::{Allowlist, EgressPlan, Generation, Network, NetworkKind};
use futures_util::future::try_join_all;

use crate::error::{self, Result};

/// The egress the daemon assigned this runner: its posture, and the registry
/// hosts an allowlist starts from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Egress {
    policy: NetworkPolicy,
    /// The registry hosts every `allow_list_egress` run reaches: the
    /// operator's, or [`PACKAGE_MANAGER_DOMAINS`] when the operator named none.
    registry: Arc<[Box<str>]>,
    /// Whether `registry` came from the operator's explicit allowlist (which
    /// may point at a private mirror) rather than the public default baseline.
    operator_registry: bool,
}

impl Egress {
    /// What a runner with no readable assignment reaches: nothing.
    pub(crate) fn closed() -> Self {
        Self {
            policy: NetworkPolicy::DenyAllEgress,
            registry: Arc::from([]),
            operator_registry: false,
        }
    }

    /// The egress `assigned` names, each registry entry cut to its host, or
    /// [`PACKAGE_MANAGER_DOMAINS`] when it names none.
    pub(crate) fn assigned(assigned: &AssignedPolicy<'_>) -> Self {
        let named = &assigned.registry_allowlist;
        let operator_registry = !named.is_empty();
        let registry = if named.is_empty() {
            PACKAGE_MANAGER_DOMAINS.map(Box::from).into()
        } else {
            named
                .iter()
                .map(|entry| Box::from(host_of(entry)))
                .collect()
        };
        Self {
            policy: assigned.network_policy,
            registry,
            operator_registry,
        }
    }

    /// The hosts an `allow_list_egress` run under `fleet` reaches, each with
    /// who named it: the registry, then the fleet's own, each cut to its host
    /// and named once, in the order first named. A host named by both is the
    /// registry's.
    pub(crate) fn hosts(&self, fleet: &FleetNetwork<'_>) -> Vec<(String, Named)> {
        let registry_source = if self.operator_registry {
            Named::Registry
        } else {
            Named::Fleet
        };
        let registry = self
            .registry
            .iter()
            .map(|host| (host.to_string(), registry_source));
        let fleet_named = fleet
            .allow
            .iter()
            .map(|entry| (host_of(entry).into_owned(), Named::Fleet));
        let mut seen = HashSet::new();
        registry
            .chain(fleet_named)
            .filter(|(host, _named)| seen.insert(host.clone()))
            .collect()
    }

    /// The kind of network every run under it is built for.
    pub(crate) const fn kind(&self) -> NetworkKind {
        match self.policy {
            NetworkPolicy::AllowAll => NetworkKind::Host,
            NetworkPolicy::DenyAllEgress => NetworkKind::Isolated,
            NetworkPolicy::AllowListEgress => NetworkKind::Allowed,
        }
    }

    /// What a run under `fleet` reaches, resolved through `resolver`.
    ///
    /// # Errors
    /// A host that does not resolve, or resolves to no IPv4 address, a host
    /// the fleet names that resolves to a blocked address, and an allowlist
    /// the sandbox engine will not take: each refuses the run before its
    /// sandbox is built.
    pub(crate) async fn bind(
        &self,
        fleet: &FleetNetwork<'_>,
        resolver: &dyn Resolve,
    ) -> Result<Bound> {
        match self.kind() {
            NetworkKind::Host => Ok(Bound::Host),
            NetworkKind::Isolated => Ok(Bound::Isolated),
            NetworkKind::Allowed => {
                let hosts = self.hosts(fleet);
                let addresses = try_join_all(
                    hosts
                        .iter()
                        .map(|(host, named)| ipv4(resolver, host, *named)),
                )
                .await?;
                Allowlist::new(addresses.into_iter().flatten().collect())
                    .map(Bound::Allowed)
                    .map_err(error::egress)
            }
        }
    }
}

/// One run's egress, resolved: what its sandbox is built to reach, and what
/// a parked sandbox must have been built to reach to serve it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Bound {
    /// Every public address.
    Host,
    /// Nothing beyond loopback.
    Isolated,
    /// The allowlist's addresses.
    Allowed(Allowlist),
}

/// The last plan number this process gave out: a sandbox's plans only rise,
/// and no sandbox outlives its process, which sweeps them all at boot.
static PLANS: AtomicU64 = AtomicU64::new(0);

impl Bound {
    /// The proved Firecracker wall for public browsing. An address list
    /// cannot distinguish different HTTPS origins on the same address.
    pub(crate) const fn permits_browser(&self, fleet: HttpEgress) -> bool {
        matches!((self, fleet), (Self::Host, HttpEgress::Public))
    }

    /// This bound as the next plan, numbered above every plan before it.
    pub(crate) fn plan(&self) -> EgressPlan<'_> {
        EgressPlan {
            generation: Generation(PLANS.fetch_add(1, Ordering::Relaxed).saturating_add(1)),
            network: self.network(),
        }
    }

    /// What it reaches by name, its addresses left out.
    pub(crate) fn reach(&self) -> Reach {
        match self {
            Self::Host => Reach::Host,
            Self::Isolated => Reach::Isolated,
            Self::Allowed(allowlist) => Reach::Allowed(allowlist.names().to_vec()),
        }
    }

    /// The network a sandbox is asked for.
    pub(crate) const fn network(&self) -> Network<'_> {
        match self {
            Self::Host => Network::Host,
            Self::Isolated => Network::Isolated,
            Self::Allowed(allowlist) => Network::Allowed(allowlist),
        }
    }
}

/// What a sandbox was built to reach, by name: what a parked sandbox is filed
/// under, so a run whose hosts resolved to new addresses still finds it and
/// the sandbox takes the new addresses in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Reach {
    /// Every public address.
    Host,
    /// Nothing beyond loopback.
    Isolated,
    /// These names, each once, in the order merged.
    Allowed(Vec<String>),
}

/// Who named a host: the operator's registry, or the fleet. A host named by
/// both is the registry's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Named {
    Registry,
    Fleet,
}

/// `host` with each IPv4 address it resolves to. A host the fleet named is
/// held to the rule `http_request` holds it to ([`unblocked`]): refused whole
/// when any address it resolves to is blocked, IPv6 included.
async fn ipv4(resolver: &dyn Resolve, host: &str, named: Named) -> Result<Vec<(String, Ipv4Addr)>> {
    let addresses = resolver
        .resolve(host)
        .await
        .map_err(error::egress_unresolved(host))?;
    let addresses = match named {
        Named::Fleet => unblocked(addresses).map_err(|_blocked| error::egress_blocked(host))?,
        Named::Registry => addresses,
    };
    let admitted: Vec<_> = addresses
        .into_iter()
        .filter_map(|address| match address {
            IpAddr::V4(v4) => Some((host.to_owned(), v4)),
            IpAddr::V6(_) => None,
        })
        .collect();
    if admitted.is_empty() {
        return Err(error::egress_no_ipv4(host));
    }
    Ok(admitted)
}

/// The host an allowlist entry names, read as `http_request` reads it
/// ([`allowlist_host`]): a port, scheme or path dropped, an address literal
/// without its brackets. The kernel set admits addresses alone, so only the
/// host is resolved, and `[::1]:80` is resolved, and judged, as the address
/// `::1`. An entry no host can be read from is resolved as written, and
/// refuses the run naming it.
fn host_of(entry: &str) -> Cow<'_, str> {
    allowlist_host(entry).map_or(Cow::Borrowed(entry), Cow::Owned)
}

#[cfg(test)]
mod tests;
