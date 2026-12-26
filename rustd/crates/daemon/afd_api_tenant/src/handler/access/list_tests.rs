use af_core::id::Uuid7;
use afd_api_wire::access::{namespace, resource_type, status};
use afd_approval::RestrictionRow;
use afd_connector::Catalogued;
use afd_connector::mcp::{AuthKind, McpServerRecord};
use afd_connector::registry::test_apps::{app_entry, native_app, read};
use afd_vault::{Classified, SecretSummary};
use jiff::Timestamp;

use super::{Provider, merge_entries};

fn id(n: u8) -> Uuid7 {
    Uuid7::parse(&format!("01900000-0000-7000-8000-00000000000{n}"))
        .unwrap_or_else(|_| unreachable!("fixed uuid"))
}

fn summary(name: &str, classified: Classified) -> SecretSummary {
    SecretSummary {
        name: name.to_owned(),
        created_at: Timestamp::UNIX_EPOCH,
        classified,
    }
}

fn restriction(ns: &str, name: &str, gate: Option<&str>) -> RestrictionRow {
    RestrictionRow {
        id: format!("res-{ns}-{name}"),
        resource_namespace: ns.to_owned(),
        resource_name: name.to_owned(),
        created_at: Timestamp::UNIX_EPOCH,
        pending_gate_id: gate.map(str::to_owned),
    }
}

fn mcp(n: u8, slug: &str, display_name: &str, enabled: bool) -> McpServerRecord {
    McpServerRecord {
        id: id(n),
        tenant_id: id(9),
        slug: slug.to_owned(),
        display_name: display_name.to_owned(),
        endpoint_url: "https://mcp.example.test".to_owned(),
        auth_kind: AuthKind::None,
        secret_name: None,
        auth_header: None,
        enabled,
        cached_tool_count: 0,
        last_probed_at: None,
        last_probe_error: None,
        resource_version: 1,
        created_at: Timestamp::UNIX_EPOCH,
        updated_at: Timestamp::UNIX_EPOCH,
    }
}

fn catalogued(app: &'static afd_connector::App, connected: bool) -> Catalogued {
    Catalogued {
        app,
        configured: true,
        connected,
        label: None,
    }
}

fn extract_summary_rows<'a>(
    items: &'a [afd_api_wire::access::AccessEntry<'static>],
) -> Vec<(&'a str, &'a str, &'a str, &'a str, Option<&'a str>)> {
    items
        .iter()
        .map(|e| {
            (
                e.resource_type.as_ref(),
                e.name.as_ref(),
                e.label.as_ref(),
                e.status.as_ref(),
                e.pending_gate_id.as_deref(),
            )
        })
        .collect()
}

#[test]
fn merge_entries_combines_apps_secrets_mcp_and_unmatched_restrictions() {
    let vault = [
        summary(
            "stripe",
            Classified::CustomSecret {
                host: Some("api.stripe.com".into()),
                shape: None,
            },
        ),
        summary(
            "hostless",
            Classified::CustomSecret {
                host: None,
                shape: None,
            },
        ),
        summary("analytics-posthog", Classified::PlatformKey),
    ];
    let mcps = [
        mcp(1, "docs", "Docs MCP", true),
        mcp(2, "bare", "", true),
        mcp(3, "off", "Disabled MCP", false),
    ];
    let restrictions = [
        restriction(namespace::VAULT, "github", Some("gate-1")),
        restriction(namespace::VAULT, "stripe", None),
        restriction(namespace::MCP, "docs", None),
        restriction(namespace::VAULT, "jira", None),
        restriction(namespace::VAULT, "attio-mcp", None),
        restriction(namespace::VAULT, "deleted-secret", None),
        restriction(namespace::MCP, "off", None),
    ];

    // Jira has no row, so it is still an app and goes by its id.
    let mut catalogue = vec![
        catalogued(native_app(Provider::GitHub), true),
        catalogued(native_app(Provider::Zoho), true),
    ];
    if let Some(app) = read(app_entry("attio-mcp")) {
        catalogue.push(catalogued(app, false));
    }

    let items = merge_entries(&vault, &catalogue, &mcps, &restrictions);
    let summary_rows = extract_summary_rows(&items);
    assert_eq!(
        summary_rows,
        vec![
            (
                resource_type::APP,
                "attio-mcp",
                "attio",
                status::RESTRICTED,
                None
            ),
            (
                resource_type::APP,
                "github",
                "GitHub",
                status::RESTRICTED,
                Some("gate-1")
            ),
            (resource_type::APP, "jira", "jira", status::RESTRICTED, None),
            (
                resource_type::APP,
                "zoho",
                "Zoho Desk",
                status::ALLOWED,
                None
            ),
            (resource_type::MCP, "bare", "bare", status::ALLOWED, None),
            (
                resource_type::MCP,
                "docs",
                "Docs MCP",
                status::RESTRICTED,
                None
            ),
            (resource_type::MCP, "off", "off", status::RESTRICTED, None),
            (
                resource_type::SECRET,
                "deleted-secret",
                "deleted-secret",
                status::RESTRICTED,
                None
            ),
            (
                resource_type::SECRET,
                "stripe",
                "stripe",
                status::RESTRICTED,
                None
            ),
        ]
    );
}

#[test]
fn mcp_entry_reflects_vault_restriction_on_backing_secret() {
    let mut keyed_mcp = mcp(4, "kb", "KB MCP", true);
    keyed_mcp.secret_name = Some("kb-secret".to_owned());
    let items = merge_entries(
        &[],
        &[],
        &[keyed_mcp],
        &[restriction(namespace::VAULT, "kb-secret", None)],
    );
    let summary: Vec<(&str, &str)> = items
        .iter()
        .map(|entry| (entry.name.as_ref(), entry.status.as_ref()))
        .collect();
    assert_eq!(summary, vec![("kb", status::RESTRICTED)]);
}

#[test]
fn dual_mcp_and_backing_secret_restrictions_both_remain_visible() {
    let mut keyed_mcp = mcp(5, "kb", "KB MCP", true);
    keyed_mcp.secret_name = Some("kb-secret".to_owned());
    let items = merge_entries(
        &[],
        &[],
        &[keyed_mcp],
        &[
            restriction(namespace::MCP, "kb", None),
            restriction(namespace::VAULT, "kb-secret", None),
        ],
    );
    let summary: Vec<(&str, &str, &str)> = items
        .iter()
        .map(|entry| {
            (
                entry.namespace.as_ref(),
                entry.name.as_ref(),
                entry.status.as_ref(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            (namespace::MCP, "kb", status::RESTRICTED),
            (namespace::VAULT, "kb-secret", status::RESTRICTED),
        ]
    );
}

#[test]
fn shared_backing_secret_restriction_marks_all_dependent_mcp_servers_restricted() {
    let mut first = mcp(6, "kb-a", "KB A", true);
    first.secret_name = Some("shared-kb".to_owned());
    let mut second = mcp(7, "kb-b", "KB B", true);
    second.secret_name = Some("shared-kb".to_owned());
    let items = merge_entries(
        &[],
        &[],
        &[first, second],
        &[restriction(namespace::VAULT, "shared-kb", None)],
    );
    let summary: Vec<(&str, &str, Option<&str>)> = items
        .iter()
        .map(|entry| {
            (
                entry.name.as_ref(),
                entry.status.as_ref(),
                entry.restriction_id.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        vec![
            ("kb-a", status::RESTRICTED, Some("res-vault-shared-kb")),
            ("kb-b", status::RESTRICTED, Some("res-vault-shared-kb")),
        ]
    );
}
