//! Credential selection by explicit [`Kind`] and workspace capability summary
//! construction for run delivery.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use afd_credential::secrets::{Connectors, Scope, Supply};
use afd_vault::{Kind, SecretSummary};

use crate::policy::approved::Approved;

/// Builds wire MCP server policy descriptors from enabled workspace servers.
pub(super) fn build_mcp_policies(
    enabled_mcp: &[afd_connector::mcp::EnabledMcpServer],
) -> Vec<af_wire::policy::McpServerPolicy<'_>> {
    enabled_mcp
        .iter()
        .map(|server| af_wire::policy::McpServerPolicy {
            slug: Cow::Borrowed(&server.slug),
            endpoint_url: Cow::Borrowed(&server.endpoint_url),
            auth_kind: Cow::Borrowed(server.auth_kind.as_str()),
            secret_name: server.secret_name.as_deref().map(Cow::Borrowed),
            auth_header: server.auth_header.as_deref().map(Cow::Borrowed),
        })
        .collect()
}

/// Hosted MCP `connection` rows allowed to deliver their `access_token` only
/// because an enabled MCP server points directly at that provider's `mcp_resource`.
pub(in crate::run) fn hosted_mcp_allowed(
    enabled_mcp: &[afd_connector::mcp::EnabledMcpServer],
) -> BTreeSet<&str> {
    enabled_mcp
        .iter()
        .filter_map(|server| {
            let name = server.secret_name.as_deref()?;
            let resource = afd_connector::Provider::parse(name)
                .and_then(afd_connector::Provider::mcp_resource)?;
            (resource == server.endpoint_url).then_some(name)
        })
        .collect()
}

pub(super) fn mcp_secret_names(
    enabled_mcp: &[afd_connector::mcp::EnabledMcpServer],
) -> BTreeSet<&str> {
    enabled_mcp
        .iter()
        .filter_map(|server| server.secret_name.as_deref())
        .collect()
}

/// Selects deliverable vault names by explicit stored [`Kind`] across approved
/// grants, workspace defaults, and enabled MCP servers.
///
/// Non-deliverable kinds (`platform_key`, `provider_key`, `custom_endpoint`,
/// `webhook_secret`, `encryption_key`, and `Unplaceable`) are omitted cleanly
/// before opening any envelope, including when an approved grant names them.
pub(super) fn collect_credential_names<'a>(
    approved: &'a Approved,
    revoked: &BTreeSet<String>,
    enabled_mcp: &'a [afd_connector::mcp::EnabledMcpServer],
    vault_entries: &'a [SecretSummary],
    connectors: &dyn Connectors,
) -> Vec<&'a str> {
    let by_name: HashMap<&str, &SecretSummary> = vault_entries
        .iter()
        .map(|entry| (entry.name.as_str(), entry))
        .collect();
    let mcp_names = mcp_secret_names(enabled_mcp);
    let hosted_mcp = hosted_mcp_allowed(enabled_mcp);

    let mut names: Vec<&'a str> = Vec::new();
    push_approved_names(
        &mut names,
        approved,
        &by_name,
        &mcp_names,
        &hosted_mcp,
        connectors,
    );
    push_workspace_defaults(&mut names, vault_entries, revoked, connectors);
    push_mcp_names(&mut names, enabled_mcp, &by_name, &hosted_mcp);
    names
}

fn push_approved_names<'a>(
    names: &mut Vec<&'a str>,
    approved: &'a Approved,
    by_name: &HashMap<&str, &SecretSummary>,
    mcp_names: &BTreeSet<&str>,
    hosted_mcp: &BTreeSet<&str>,
    connectors: &dyn Connectors,
) {
    for name in approved.names() {
        // Keep genuinely absent names so `declared()` reports missing credentials.
        let deliverable = by_name.get(name).is_none_or(|entry| match entry.kind() {
            Some(Kind::CustomSecret) => entry.host().is_some() || mcp_names.contains(name),
            Some(Kind::Connection) => {
                connectors
                    .resolve(name)
                    .is_some_and(|connector| connector.supply() == Supply::OnDemand)
                    || hosted_mcp.contains(name)
            }
            _ => false,
        });
        if deliverable && !names.contains(&name) {
            names.push(name);
        }
    }
}

fn push_workspace_defaults<'a>(
    names: &mut Vec<&'a str>,
    vault_entries: &'a [SecretSummary],
    revoked: &BTreeSet<String>,
    connectors: &dyn Connectors,
) {
    for entry in vault_entries {
        if revoked.contains(&entry.name) {
            continue;
        }
        let workspace_default = match entry.kind() {
            Some(Kind::CustomSecret) => entry.host().is_some(),
            Some(Kind::Connection) => connectors.resolve(&entry.name).is_some_and(|connector| {
                connector.supply() == Supply::OnDemand && connector.scope() == Scope::None
            }),
            _ => false,
        };
        if workspace_default && !names.contains(&entry.name.as_str()) {
            names.push(entry.name.as_str());
        }
    }
}

fn push_mcp_names<'a>(
    names: &mut Vec<&'a str>,
    enabled_mcp: &'a [afd_connector::mcp::EnabledMcpServer],
    by_name: &HashMap<&str, &SecretSummary>,
    hosted_mcp: &BTreeSet<&str>,
) {
    for server in enabled_mcp {
        let Some(secret) = server.secret_name.as_deref() else {
            continue;
        };
        let eligible = by_name.get(secret).is_none_or(|entry| {
            entry.kind() == Some(Kind::CustomSecret)
                || (entry.kind() == Some(Kind::Connection) && hosted_mcp.contains(secret))
        });
        if eligible && !names.contains(&secret) {
            names.push(secret);
        }
    }
}

pub(super) fn build_workspace_capabilities(
    declared: &afd_credential::secrets::Declared,
    enabled_mcp: &[afd_connector::mcp::EnabledMcpServer],
    network: crate::policy::Network,
) -> Option<af_wire::run::WorkspaceCapabilities<'static>> {
    let (mut sign_ins, claimed_hosts) = mintable_sign_ins(declared, network);
    append_static_sign_ins(&mut sign_ins, declared, &claimed_hosts, network);
    let mcp_servers: Vec<af_wire::run::McpCapability<'static>> = enabled_mcp
        .iter()
        .map(|server| af_wire::run::McpCapability {
            slug: Cow::Owned(server.slug.clone()),
            display_name: Cow::Owned(server.display_name.clone()),
        })
        .collect();
    let capabilities = af_wire::run::WorkspaceCapabilities {
        sign_ins,
        mcp_servers,
    };
    (!capabilities.is_empty()).then_some(capabilities)
}

fn is_host_reachable(host: &str, network: crate::policy::Network) -> bool {
    network.http_egress == af_fleet_runtime::config::HttpEgress::Public
        || (network.package_domains && af_wire::policy::PACKAGE_MANAGER_DOMAINS.contains(&host))
}

fn mintable_sign_ins(
    declared: &afd_credential::secrets::Declared,
    network: crate::policy::Network,
) -> (Vec<af_wire::run::SignInSummary<'static>>, BTreeSet<String>) {
    let mut sign_ins = Vec::new();
    let mut claimed = BTreeSet::new();
    for entry in declared.mintable() {
        let hosts: Vec<Cow<'static, str>> = entry
            .allowed_hosts
            .iter()
            .filter_map(|raw| af_egress::canonical_host(raw))
            .filter(|host| {
                claimed.insert(host.clone());
                is_host_reachable(host, network)
            })
            .map(Cow::Owned)
            .collect();
        if !hosts.is_empty() {
            sign_ins.push(af_wire::run::SignInSummary {
                name: Cow::Owned(entry.name.as_ref().to_owned()),
                hosts,
            });
        }
    }
    (sign_ins, claimed)
}

fn append_static_sign_ins(
    sign_ins: &mut Vec<af_wire::run::SignInSummary<'static>>,
    declared: &afd_credential::secrets::Declared,
    claimed_hosts: &BTreeSet<String>,
    network: crate::policy::Network,
) {
    for (name, value) in declared.secrets_map() {
        let Some(fields) = value.as_object() else {
            continue;
        };
        let Ok(sign_in) = af_secrets::SignIn::parse(fields) else {
            continue;
        };
        let Some(host) = sign_in.host() else {
            continue;
        };
        if claimed_hosts.contains(host) || !is_host_reachable(host, network) {
            continue;
        }
        sign_ins.push(af_wire::run::SignInSummary {
            name: Cow::Owned(name.clone()),
            hosts: vec![Cow::Owned(host.to_owned())],
        });
    }
}

pub(super) fn filter_enabled_mcp(
    enabled_mcp: &mut Vec<afd_connector::mcp::EnabledMcpServer>,
    revoked: &BTreeSet<String>,
    has_workspace_mcp: bool,
) {
    enabled_mcp.retain(|server| {
        !server
            .secret_name
            .as_ref()
            .is_some_and(|name| revoked.contains(name))
    });
    if !has_workspace_mcp {
        enabled_mcp.retain(|server| {
            !server.secret_name.as_deref().is_some_and(|name| {
                afd_connector::Provider::parse(name)
                    .and_then(afd_connector::Provider::mcp_resource)
                    .is_some()
            })
        });
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashMap};

    use afd_connector::mcp::{AuthKind, EnabledMcpServer};
    use serde_json::json;

    use super::{append_static_sign_ins, filter_enabled_mcp, push_mcp_names};

    fn mcp(slug: &str, secret_name: Option<&str>) -> EnabledMcpServer {
        EnabledMcpServer {
            slug: slug.to_owned(),
            display_name: slug.to_owned(),
            endpoint_url: "https://mcp.example.test/v1".to_owned(),
            auth_kind: AuthKind::None,
            auth_header: None,
            secret_name: secret_name.map(str::to_owned),
        }
    }

    #[test]
    fn filter_and_push_mcp_names_drop_revoked_and_unprepared_hosted_servers() {
        let mut servers = vec![
            mcp("public", None),
            mcp("revoked-srv", Some("revoked-sec")),
            mcp("notion", Some("notion-mcp")),
            mcp("custom", Some("custom-sec")),
        ];
        filter_enabled_mcp(
            &mut servers,
            &BTreeSet::from(["revoked-sec".to_owned()]),
            false,
        );
        let slugs: Vec<&str> = servers.iter().map(|s| s.slug.as_str()).collect();
        assert_eq!(slugs, ["public", "custom"]);

        let mut names = Vec::new();
        push_mcp_names(&mut names, &servers, &HashMap::new(), &BTreeSet::new());
        assert_eq!(names, ["custom-sec"]);

        let declared = afd_credential::secrets::Declared::with_parts(
            [
                ("scalar", json!(42)),
                ("bad-shape", json!({"api_key": "k"})),
                ("ok", json!({"host": "api.ok.test", "token": "t"})),
            ],
            [],
        );
        let mut sign_ins = Vec::new();
        append_static_sign_ins(
            &mut sign_ins,
            &declared,
            &BTreeSet::new(),
            crate::policy::Network {
                http_egress: af_fleet_runtime::config::HttpEgress::Public,
                package_domains: false,
            },
        );
        assert_eq!(sign_ins.len(), 1);
    }
}
