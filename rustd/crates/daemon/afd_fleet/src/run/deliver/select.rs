//! Credential selection by explicit [`Kind`] and workspace capability summary
//! construction for run delivery.
//!
//! Every workspace host-bound `custom_secret`, connected on-demand app
//! (including GitHub, Linear, Jira, Zoho), and enabled MCP server is delivered
//! by default unless explicitly restricted in `fleet.access_restrictions`.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use afd_credential::secrets::{Connectors, Supply};
use afd_vault::{Kind, SecretSummary};

use crate::policy::access::Restrictions;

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

/// Selects deliverable vault names by explicit stored [`Kind`] across
/// workspace defaults and enabled MCP servers, excluding active per-fleet
/// `restrictions`.
///
/// Non-deliverable kinds (`platform_key`, `provider_key`, `custom_endpoint`,
/// `webhook_secret`, `encryption_key`, and `Unplaceable`) are always omitted
/// before opening any envelope.
pub(super) fn collect_credential_names<'a>(
    restrictions: &Restrictions,
    enabled_mcp: &'a [afd_connector::mcp::EnabledMcpServer],
    hosted_mcp: &BTreeSet<&str>,
    vault_entries: &'a [SecretSummary],
    connectors: &dyn Connectors,
) -> Vec<&'a str> {
    let by_name: HashMap<&str, &SecretSummary> = vault_entries
        .iter()
        .map(|entry| (entry.name.as_str(), entry))
        .collect();

    let mut names: Vec<&'a str> = Vec::new();
    push_workspace_defaults(&mut names, vault_entries, restrictions, connectors);
    push_mcp_names(&mut names, enabled_mcp, &by_name, hosted_mcp);
    names
}

fn push_workspace_defaults<'a>(
    names: &mut Vec<&'a str>,
    vault_entries: &'a [SecretSummary],
    restrictions: &Restrictions,
    connectors: &dyn Connectors,
) {
    for entry in vault_entries {
        if restrictions.is_vault_restricted(&entry.name) {
            continue;
        }
        let workspace_default = match entry.kind() {
            Some(Kind::CustomSecret) => entry.host().is_some(),
            Some(Kind::Connection) => connectors
                .resolve(&entry.name)
                .is_some_and(|connector| connector.supply() == Supply::OnDemand),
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
    enabled_mcp: &mut Vec<afd_connector::mcp::EnabledMcpServer>,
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
        enabled_mcp.retain(|server| {
            !server.secret_name.as_deref().is_some_and(|name| {
                afd_connector::Provider::parse(name)
                    .and_then(afd_connector::Provider::mcp_resource)
                    .is_some()
            })
        });
    }
}

#[derive(serde::Deserialize)]
struct EventRepoEnvelope<'a> {
    #[serde(borrow, default, alias = "repo")]
    repository: Option<EventRepoField<'a>>,
}

#[derive(serde::Deserialize)]
#[serde(untagged)]
enum EventRepoField<'a> {
    #[serde(borrow)]
    Name(Cow<'a, str>),
    Object {
        #[serde(borrow, default)]
        full_name: Option<Cow<'a, str>>,
    },
}

const MAX_EVENT_REPOSITORY_BYTES: usize = 256;
const ACTOR_GITHUB_APP: &str = "github-app";
const ACTOR_GITHUB_WEBHOOK: &str = "webhook:github";

/// Extracts a validated GitHub `owner/name` repository from an incoming GitHub
/// App or GitHub webhook event body so the runner clones the event's repository
/// automatically without letting unrelated webhooks inject arbitrary repos.
pub(super) fn event_repository(actor: &str, request_json: &str) -> Option<String> {
    if actor != ACTOR_GITHUB_APP && actor != ACTOR_GITHUB_WEBHOOK {
        return None;
    }
    let parsed: EventRepoEnvelope<'_> = serde_json::from_str(request_json).ok()?;
    let raw = match parsed.repository? {
        EventRepoField::Name(name) => name,
        EventRepoField::Object { full_name } => full_name?,
    };
    let trimmed = raw.trim();
    if trimmed.len() > MAX_EVENT_REPOSITORY_BYTES {
        return None;
    }
    let (owner, name) = trimmed.split_once('/')?;
    (valid_github_segment(owner) && valid_github_segment(name)).then(|| trimmed.to_owned())
}

fn valid_github_segment(segment: &str) -> bool {
    !segment.is_empty()
        && segment != "."
        && segment != ".."
        && segment
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeSet, HashMap};

    use afd_connector::mcp::{AuthKind, EnabledMcpServer};
    use serde_json::json;

    use super::{append_static_sign_ins, filter_enabled_mcp, push_mcp_names};
    use crate::policy::access::Restrictions;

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
            crate::policy::Network {
                http_egress: af_fleet_runtime::config::HttpEgress::Public,
                package_domains: false,
            },
        );
        assert_eq!(sign_ins.len(), 1);
    }
}
