//! Two shapes a fleet's row and grants take on their way to the wire.
//!
//! Only three outbound egress postures exist:
//! 1. **Public internet:** `HttpEgress::Public`.
//! 2. **Restrict (No public):** `HttpEgress::Restricted`, `package_manager_domains = false`.
//! 3. **Packages:** `HttpEgress::Restricted`, `package_manager_domains = true`.
//!
//! Per-host allowlists are intentionally empty here: MCP server endpoints and
//! external integrations fail closed whenever `Public internet` is off.

use std::borrow::Cow;

use af_fleet_runtime::config::{Access, HttpEgress as Stored, RepositoryBinding as Approved};
use af_wire::policy::{HttpEgress, NetworkPolicy, RepositoryAccess, RepositoryBinding};

/// The fleet row's two network toggles, as a person set them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Network {
    /// `fleet.fleets.http_egress`: restricted (no public internet), or public.
    pub http_egress: Stored,
    /// `fleet.fleets.package_domains`: whether curated package/toolchain hosts
    /// are reachable from a restricted fleet.
    pub package_domains: bool,
}

/// Maps the fleet's two network toggles onto [`NetworkPolicy`].
pub(super) const fn network(toggles: Network) -> NetworkPolicy {
    NetworkPolicy {
        http_egress: match toggles.http_egress {
            Stored::Restricted => HttpEgress::Restricted,
            Stored::Public => HttpEgress::Public,
        },
        package_manager_domains: toggles.package_domains,
    }
}

/// The binding a run is TOLD, from the scope a person APPROVED.
///
/// The `match` is exhaustive, so a new access level is a compile error here
/// rather than a value silently dropped on the way to the runner — which is
/// what makes the runner's refusal and the mint's scoping agree about one
/// binding. Owned, because the binding is parsed per run from the grant row.
pub(super) fn wire_binding(
    approved: &Approved,
    repair_branch: Option<&str>,
) -> RepositoryBinding<'static> {
    RepositoryBinding {
        repositories: approved
            .repositories()
            .iter()
            .map(|name| Cow::Owned(name.to_string()))
            .collect(),
        access: match approved.access() {
            Access::Read => RepositoryAccess::Read,
            Access::Write => RepositoryAccess::Write,
        },
        bases: approved
            .bases()
            .iter()
            .map(|(repo, base)| (Cow::Owned(repo.to_string()), Cow::Owned(base.to_string())))
            .collect(),
        providers: approved
            .providers()
            .iter()
            .map(|(repo, provider)| {
                (
                    Cow::Owned(repo.to_string()),
                    Cow::Owned(provider.to_string()),
                )
            })
            .collect(),
        origins: approved
            .origins()
            .iter()
            .map(|(repo, origin)| (Cow::Owned(repo.to_string()), Cow::Owned(origin.to_string())))
            .collect(),
        repair_branch: repair_branch.map(|branch| Cow::Owned(branch.to_owned())),
    }
}

#[cfg(test)]
mod tests;
