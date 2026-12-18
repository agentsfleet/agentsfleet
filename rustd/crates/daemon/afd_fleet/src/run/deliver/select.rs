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
pub(super) fn hosted_mcp_allowed(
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
    for name in approved.names() {
        let deliverable = match by_name.get(name) {
            Some(entry) => match entry.kind() {
                Some(Kind::CustomSecret) => entry.host().is_some() || mcp_names.contains(name),
                Some(Kind::Connection) => {
                    connectors
                        .resolve(name)
                        .is_some_and(|connector| connector.supply() == Supply::OnDemand)
                        || hosted_mcp.contains(name)
                }
                _ => false,
            },
            // Keep genuinely absent names so `declared()` reports missing credentials.
            None => true,
        };
        if deliverable && !names.contains(&name) {
            names.push(name);
        }
    }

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

    for server in enabled_mcp {
        let Some(secret) = server.secret_name.as_deref() else {
            continue;
        };
        let eligible = match by_name.get(secret) {
            Some(entry) => {
                entry.kind() == Some(Kind::CustomSecret)
                    || (entry.kind() == Some(Kind::Connection) && hosted_mcp.contains(secret))
            }
            None => true,
        };
        if eligible && !names.contains(&secret) {
            names.push(secret);
        }
    }
    names
}

pub(super) fn build_workspace_capabilities(
    declared: &afd_credential::secrets::Declared,
    enabled_mcp: &[afd_connector::mcp::EnabledMcpServer],
    network: crate::policy::Network,
) -> Option<af_wire::run::WorkspaceCapabilities<'static>> {
    let host_reachable = |host: &str| {
        network.http_egress == af_fleet_runtime::config::HttpEgress::Public
            || (network.package_domains
                && af_wire::policy::PACKAGE_MANAGER_DOMAINS.contains(&host))
    };

    let mut sign_ins: Vec<af_wire::run::SignInSummary<'static>> = Vec::new();
    for entry in declared.mintable() {
        let hosts: Vec<Cow<'static, str>> = entry
            .allowed_hosts
            .iter()
            .filter_map(|raw| af_egress::canonical_host(raw))
            .filter(|host| host_reachable(host))
            .map(Cow::Owned)
            .collect();
        if hosts.is_empty() {
            continue;
        }
        sign_ins.push(af_wire::run::SignInSummary {
            name: Cow::Owned(entry.name.as_ref().to_owned()),
            hosts,
        });
    }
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
        if !host_reachable(host) {
            continue;
        }
        sign_ins.push(af_wire::run::SignInSummary {
            name: Cow::Owned(name.clone()),
            hosts: vec![Cow::Owned(host.to_owned())],
        });
    }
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
