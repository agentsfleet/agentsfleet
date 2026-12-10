//! Two shapes a fleet's row and grants take on their way to the wire.
//!
//! Both are conversions with one rule each that is not obvious from the types,
//! which is why they are here with their tests rather than inline in the
//! assembly: a reader checking "what may a fleet with nothing approved reach"
//! should find the answer beside the assertion that proves it.

use std::borrow::Cow;

use af_fleet_runtime::config::{Access, HttpEgress as Stored, RepositoryBinding as Approved};
use af_wire::policy::{HttpEgress, NetworkPolicy, RepositoryAccess, RepositoryBinding};
use serde_json::{Map, Value};

/// The field of a static secret naming the one host it may be sent to.
const FIELD_HOST: &str = "host";

/// The standard API host for a connected first-party provider integration,
/// assembled uniformly into `network_policy.allow` alongside static secret
/// hosts, approved web hosts, and enabled MCP server hosts.
pub(super) fn integration_api_host(integration: &str) -> Option<&'static str> {
    match integration {
        "github" => Some("api.github.com"),
        "slack" => Some("slack.com"),
        "linear" => Some("api.linear.app"),
        "jira" => Some("api.atlassian.com"),
        "zoho" => Some("desk.zoho.com"),
        _ => None,
    }
}

/// The fleet row's two network toggles, as a person set them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Network {
    /// `fleet.fleets.http_egress`: restricted to named hosts, or public.
    pub http_egress: Stored,
    /// `fleet.fleets.package_domains`: whether the package registries are
    /// reachable from a restricted fleet.
    pub package_domains: bool,
}

/// The fleet's network policy: its two toggles, and an `allow` list naming
/// every allowed host uniformly — static secret hosts, approved web hosts,
/// connected provider API hosts, and enabled MCP server hosts.
pub(super) fn network<'a>(
    toggles: Network,
    statics: &'a Map<String, Value>,
    extra_hosts: impl IntoIterator<Item = &'a str>,
) -> NetworkPolicy<'static> {
    let hosts = statics
        .values()
        .filter_map(|stored| stored.get(FIELD_HOST).and_then(Value::as_str))
        .chain(extra_hosts);
    let allow = hosts.fold(Vec::new(), |mut allow: Vec<Cow<'static, str>>, host| {
        if !allow.iter().any(|named| named.eq_ignore_ascii_case(host)) {
            allow.push(Cow::Owned(host.to_owned()));
        }
        allow
    });
    NetworkPolicy {
        http_egress: match toggles.http_egress {
            Stored::Restricted => HttpEgress::Restricted,
            Stored::Public => HttpEgress::Public,
        },
        package_manager_domains: toggles.package_domains,
        allow,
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
        repair_branch: repair_branch.map(|branch| Cow::Owned(branch.to_owned())),
    }
}

#[cfg(test)]
mod tests;
