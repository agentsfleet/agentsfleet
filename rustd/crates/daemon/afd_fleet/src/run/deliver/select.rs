//! Credential selection by explicit [`Kind`] and workspace capability summary
//! construction for run delivery.
//!
//! Every workspace host-bound `custom_secret`, connected on-demand app
//! (including GitHub, Linear, Jira, Zoho), and enabled MCP server is delivered
//! by default unless explicitly restricted in `fleet.access_restrictions`.

use std::borrow::Cow;
use std::collections::BTreeSet;

use afd_credential::secrets::{AppCredentials, Supply};
use afd_vault::Kind;
#[cfg(test)]
use afd_vault::SecretSummary;

use crate::policy::access::Restrictions;

/// Builds wire MCP server policy descriptors from enabled workspace servers.
pub(super) fn build_mcp_policies(
    enabled_mcp: &[afd_app::mcp::EnabledMcpServer],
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
    enabled_mcp: &[afd_app::mcp::EnabledMcpServer],
) -> BTreeSet<&str> {
    enabled_mcp
        .iter()
        .filter_map(|server| {
            let resource = server.provider?.mcp_resource()?;
            let direct = resource == server.endpoint_url
                && server.auth_kind == afd_app::mcp::AuthKind::BearerSecret;
            direct.then_some(server.secret_name.as_deref()?)
        })
        .collect()
}

/// Non-secret workspace vault metadata projected for run delivery selection.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct WorkspaceSecret {
    pub(super) name: String,
    pub(super) kind: Option<Kind>,
    pub(super) host: Option<String>,
}

impl WorkspaceSecret {
    pub(super) fn from_projection(
        name: String,
        meta_kind: Option<&str>,
        meta_host: Option<String>,
    ) -> Self {
        let kind = meta_kind.and_then(Kind::parse);
        let host = if kind == Some(Kind::CustomSecret) {
            meta_host
        } else {
            None
        };
        Self { name, kind, host }
    }
}

pub(super) trait SecretEntry {
    fn name(&self) -> &str;
    fn kind(&self) -> Option<Kind>;
    fn host(&self) -> Option<&str>;
}

impl SecretEntry for WorkspaceSecret {
    fn name(&self) -> &str {
        &self.name
    }

    fn kind(&self) -> Option<Kind> {
        self.kind
    }

    fn host(&self) -> Option<&str> {
        self.host.as_deref()
    }
}

#[cfg(test)]
impl SecretEntry for SecretSummary {
    fn name(&self) -> &str {
        &self.name
    }

    fn kind(&self) -> Option<Kind> {
        Self::kind(self)
    }

    fn host(&self) -> Option<&str> {
        Self::host(self)
    }
}

/// Selects deliverable workspace `custom_secret` names by explicit stored [`Kind`],
/// excluding active per-fleet `restrictions`.
pub(super) fn collect_workspace_secret_names<'a, E: SecretEntry>(
    restrictions: &Restrictions,
    vault_entries: &'a [E],
) -> Vec<&'a str> {
    let mut names: Vec<&'a str> = Vec::new();
    for entry in vault_entries {
        if restrictions.is_vault_restricted(entry.name()) {
            continue;
        }
        if entry.kind() == Some(Kind::CustomSecret)
            && entry.host().is_some()
            && !names.contains(&entry.name())
        {
            names.push(entry.name());
        }
    }
    names
}

/// Selects deliverable organization credential names (`vault.tenant_secrets`):
/// unrestricted on-demand connected apps (`Kind::Connection`) plus enabled MCP
/// server credentials (inline `mcp:<id>` tokens and hosted-MCP connections).
pub(super) fn collect_tenant_secret_names<'a>(
    restrictions: &Restrictions,
    enabled_mcp: &'a [afd_app::mcp::EnabledMcpServer],
    hosted_mcp: &BTreeSet<&str>,
    org_connection_names: &'a [String],
    apps: &dyn AppCredentials,
) -> Vec<&'a str> {
    let mut names: Vec<&'a str> = Vec::new();
    for name in org_connection_names {
        if restrictions.is_vault_restricted(name) {
            continue;
        }
        let on_demand = apps
            .resolve(name)
            .is_some_and(|entry| entry.supply() == Supply::OnDemand);
        if on_demand && !names.contains(&name.as_str()) {
            names.push(name.as_str());
        }
    }
    push_mcp_names(&mut names, enabled_mcp, hosted_mcp);
    names
}

fn push_mcp_names<'a>(
    names: &mut Vec<&'a str>,
    enabled_mcp: &'a [afd_app::mcp::EnabledMcpServer],
    hosted_mcp: &BTreeSet<&str>,
) {
    for server in enabled_mcp {
        let Some(secret) = server.secret_name.as_deref() else {
            continue;
        };
        let eligible = server.provider.is_none() || hosted_mcp.contains(secret);
        if eligible && !names.contains(&secret) {
            names.push(secret);
        }
    }
}

pub(super) fn build_workspace_capabilities(
    declared: &afd_credential::secrets::Declared,
    enabled_mcp: &[afd_app::mcp::EnabledMcpServer],
    network: crate::policy::Network,
) -> Option<af_wire::run::WorkspaceCapabilities<'static>> {
    let mut sign_ins = mintable_sign_ins(declared, network);
    append_static_sign_ins(&mut sign_ins, declared, network);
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
) -> Vec<af_wire::run::SignInSummary<'static>> {
    let mut sign_ins = Vec::new();
    for entry in declared.mintable() {
        let hosts: Vec<Cow<'static, str>> = entry
            .allowed_hosts
            .iter()
            .filter_map(|raw| af_egress::canonical_host(raw))
            .filter(|host| is_host_reachable(host, network))
            .map(Cow::Owned)
            .collect();
        if !hosts.is_empty() {
            sign_ins.push(af_wire::run::SignInSummary {
                name: Cow::Owned(entry.name.as_ref().to_owned()),
                hosts,
            });
        }
    }
    sign_ins
}

fn append_static_sign_ins(
    sign_ins: &mut Vec<af_wire::run::SignInSummary<'static>>,
    declared: &afd_credential::secrets::Declared,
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
        if !is_host_reachable(host, network) {
            continue;
        }
        sign_ins.push(af_wire::run::SignInSummary {
            name: Cow::Owned(name.clone()),
            hosts: vec![Cow::Owned(host.to_owned())],
        });
    }
}

/// Drops enabled MCP servers explicitly restricted by slug (`mcp` namespace)
/// or backed by a restricted vault secret (`vault` namespace), as well as
/// hosted MCP servers when no `workspace_mcp` preparer is wired.
pub(super) fn filter_enabled_mcp(
    enabled_mcp: &mut Vec<afd_app::mcp::EnabledMcpServer>,
    restrictions: &Restrictions,
    has_workspace_mcp: bool,
) {
    enabled_mcp.retain(|server| {
        !restrictions.is_mcp_restricted(&server.slug)
            && !server
                .secret_name
                .as_ref()
                .is_some_and(|name| restrictions.is_vault_restricted(name))
    });
    if !has_workspace_mcp {
        enabled_mcp.retain(|server| server.provider.is_none());
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use afd_app::mcp::{AuthKind, EnabledMcpServer};
    use afd_app::registry::test_apps::hosted_app;
    use serde_json::json;

    use super::{append_static_sign_ins, filter_enabled_mcp, push_mcp_names};
    use crate::policy::access::Restrictions;

    fn mcp(slug: &str, secret_name: Option<&str>) -> EnabledMcpServer {
        EnabledMcpServer {
            provider: secret_name
                .filter(|name| name.ends_with("-mcp"))
                .map(hosted_app),
            slug: slug.to_owned(),
            display_name: slug.to_owned(),
            endpoint_url: "https://mcp.example.test/v1".to_owned(),
            auth_kind: AuthKind::None,
            auth_header: None,
            secret_name: secret_name.map(str::to_owned),
        }
    }

    #[test]
    fn filter_drops_mcp_slug_restrictions_vault_secret_restrictions_and_unprepared_hosted() {
        let mut servers = vec![
            mcp("public", None),
            mcp("blocked-no-secret", None),
            mcp("revoked-srv", Some("revoked-sec")),
            mcp("notion", Some("notion-mcp")),
            mcp("custom", Some("custom-sec")),
        ];
        filter_enabled_mcp(
            &mut servers,
            &Restrictions::from_parts(["revoked-sec"], ["blocked-no-secret"]),
            false,
        );
        let slugs: Vec<&str> = servers.iter().map(|s| s.slug.as_str()).collect();
        assert_eq!(slugs, ["public", "custom"]);

        let mut names = Vec::new();
        push_mcp_names(&mut names, &servers, &BTreeSet::new());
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
            crate::policy::Network {
                http_egress: af_fleet_runtime::config::HttpEgress::Public,
                package_domains: false,
            },
        );
        assert_eq!(sign_ins.len(), 1);
    }
}
