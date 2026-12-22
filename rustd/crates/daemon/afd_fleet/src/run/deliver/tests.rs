//! Delivery policy tests: branches, kind-based credential filtering, and MCP.
#![expect(
    clippy::expect_used,
    reason = "a test asserts by panicking; the manifest's restriction set is for the daemon"
)]

use std::collections::BTreeSet;

use super::RunService;
use af_core::repair;
use af_fleet_runtime::config::RepositoryBinding;
use af_secrets::Shape;
use afd_api_wire::grant::grant_type;
use afd_credential::secrets::Registry;
use afd_vault::{Classified, SecretSummary};
use serde_json::json;

fn binding(access: &str) -> RepositoryBinding {
    let mut scope = serde_json::Map::new();
    scope.insert("repositories".to_owned(), json!(["acme/widgets"]));
    scope.insert("access".to_owned(), json!(access));
    if access == "write" {
        scope.insert("base".to_owned(), json!("main"));
    }
    RepositoryBinding::parse(&serde_json::Value::Object(scope).to_string())
        .expect("an approved scope the parser reads")
}

fn summary(name: &str, classified: Classified) -> SecretSummary {
    SecretSummary {
        name: name.to_owned(),
        created_at: jiff::Timestamp::UNIX_EPOCH,
        classified,
    }
}

const MINTED_EVENT: &str = "1900000000000-1";
const NEXT_MINTED_EVENT: &str = "1900000000000-2";

#[test]
fn only_a_write_binding_is_given_a_branch() {
    assert_eq!(RunService::repair_branch(MINTED_EVENT, None), None);
    assert_eq!(
        RunService::repair_branch(MINTED_EVENT, Some(&binding("read"))),
        None
    );
    assert!(RunService::repair_branch(MINTED_EVENT, Some(&binding("write"))).is_some());
}

#[test]
fn the_branch_names_the_event_and_carries_nothing_else() {
    let write = binding("write");
    let branch = RunService::repair_branch(MINTED_EVENT, Some(&write))
        .expect("a write binding is given a branch");

    assert!(branch.starts_with(repair::PREFIX), "{branch}");
    assert!(!branch.contains("acme"), "{branch}");
    assert!(!branch.contains("widgets"), "{branch}");
    assert_eq!(
        Some(branch),
        RunService::repair_branch(MINTED_EVENT, Some(&write)),
        "the same event resolves the same branch"
    );
}

#[test]
fn two_events_are_never_given_one_branch() {
    let write = binding("write");
    assert_ne!(
        RunService::repair_branch(MINTED_EVENT, Some(&write)),
        RunService::repair_branch(NEXT_MINTED_EVENT, Some(&write))
    );
}

#[cfg(feature = "test-util")]
#[tokio::test]
async fn unread_grants_are_raised_and_nothing_is_issued() {
    use crate::run::test_dead;

    let checked = super::CheckedFleetWork {
        attempt_id: test_dead::id(9),
        acquired: test_dead::acquired(),
        installed: crate::run::installed::Installed {
            workspace_id: test_dead::id(2),
            name: "Support triage".to_owned(),
            model_ref: "anthropic/claude-opus-5".to_owned(),
            http_egress: af_fleet_runtime::config::HttpEgress::Restricted,
            package_domains: false,
        },
        event_type: af_wire::turn::TurnKind::Chat,
        resolved: afd_credential::provider::Resolved::new(
            afd_billing::Posture::Platform,
            "anthropic".into(),
            "claude-opus-5".into(),
            200_000,
            None,
            af_crypto::secret::SecretString::new("sk-ant-not-a-real-key".to_owned()),
        ),
        billed: crate::run::start_check::Billed {
            tenant_id: test_dead::id(3),
            posture: afd_billing::Posture::Platform,
            provider: "anthropic".into(),
            model: "claude-opus-5".into(),
        },
    };
    let mut emitted = 0;

    let delivered = test_dead::plane()
        .deliver_with(
            &test_dead::id(9),
            checked,
            test_dead::AT,
            std::time::Instant::now(),
            &mut |_run, _metadata| emitted += 1,
        )
        .await;

    let fault = delivered.err().expect("the grants read meets the outage");
    assert!(fault.is_datastore_unavailable(), "{fault}");
    assert_eq!(emitted, 0, "nothing is issued without its grants");
}

#[test]
fn should_never_deliver_a_platform_key() {
    let entries = [
        summary("analytics-posthog", Classified::PlatformKey),
        summary("app-sentry-mcp", Classified::PlatformKey),
        summary(afd_vault::CHECKPOINT_KEY_NAME, Classified::EncryptionKey),
        summary("hook", Classified::WebhookSecret),
        summary("corrupt", Classified::Unplaceable),
        summary("notion-mcp", Classified::Connection),
        summary(
            "manual-token",
            Classified::CustomSecret {
                host: Some("api.example.com".into()),
                shape: Some(Shape::Token),
            },
        ),
    ];
    // Even an explicit approved grant naming a platform_key or encryption_key is omitted.
    let approved: crate::policy::approved::Approved = [
        crate::policy::approved::ApprovedGrant {
            name: "analytics-posthog".to_owned(),
            grant_type: grant_type::SECRET.to_owned(),
            scope: None,
        },
        crate::policy::approved::ApprovedGrant {
            name: afd_vault::CHECKPOINT_KEY_NAME.to_owned(),
            grant_type: grant_type::SECRET.to_owned(),
            scope: None,
        },
        crate::policy::approved::ApprovedGrant {
            name: "corrupt".to_owned(),
            grant_type: grant_type::SECRET.to_owned(),
            scope: None,
        },
    ]
    .into_iter()
    .collect();
    let revoked = BTreeSet::new();
    assert_eq!(
        super::collect_credential_names(&approved, &revoked, &[], &entries, &Registry::SHIPPED),
        ["manual-token"]
    );
}

#[test]
fn should_deliver_only_secrets_something_can_send() {
    let entries = [
        summary(
            "stripe",
            Classified::CustomSecret {
                host: Some("api.stripe.com".into()),
                shape: Some(Shape::Token),
            },
        ),
        summary(
            "hostless-unused",
            Classified::CustomSecret {
                host: None,
                shape: Some(Shape::Token),
            },
        ),
        summary("slack", Classified::Connection),
        summary("pushover", Classified::Connection),
        summary("linear", Classified::Connection),
        summary("github", Classified::Connection),
    ];
    let approved = crate::policy::approved::Approved::none();
    let revoked = BTreeSet::new();
    assert_eq!(
        super::collect_credential_names(&approved, &revoked, &[], &entries, &Registry::SHIPPED),
        ["stripe", "linear"]
    );
}

#[test]
fn enabled_mcp_servers_populate_policies_credentials_and_capabilities() {
    let enabled = [
        afd_connector::mcp::EnabledMcpServer {
            slug: "docs".to_owned(),
            display_name: "Docs MCP".to_owned(),
            endpoint_url: "https://docs.example/mcp".to_owned(),
            auth_kind: afd_connector::mcp::AuthKind::HeaderSecret,
            secret_name: Some("docs-token".to_owned()),
            auth_header: Some("x-docs-key".to_owned()),
        },
        afd_connector::mcp::EnabledMcpServer {
            slug: "notion-mcp".to_owned(),
            display_name: "Notion".to_owned(),
            endpoint_url: "https://mcp.notion.com/mcp".to_owned(),
            auth_kind: afd_connector::mcp::AuthKind::BearerSecret,
            secret_name: Some("notion-mcp".to_owned()),
            auth_header: None,
        },
    ];
    let policies = super::build_mcp_policies(&enabled);
    assert_eq!(policies.len(), 2);

    let approved = crate::policy::approved::Approved::none();
    let revoked = BTreeSet::from(["revoked-secret".to_owned()]);
    let entries = [
        summary(
            "revoked-secret",
            Classified::CustomSecret {
                host: Some("api.revoked.example".into()),
                shape: Some(Shape::Token),
            },
        ),
        summary(
            "docs-token",
            Classified::CustomSecret {
                host: None,
                shape: Some(Shape::Token),
            },
        ),
        summary("notion-mcp", Classified::Connection),
    ];
    assert_eq!(
        super::collect_credential_names(
            &approved,
            &revoked,
            &enabled,
            &entries,
            &Registry::SHIPPED
        ),
        ["docs-token", "notion-mcp"]
    );
    assert!(super::hosted_mcp_allowed(&enabled).contains("notion-mcp"));

    let declared = afd_credential::secrets::Declared::default();
    let public_net = crate::policy::Network {
        http_egress: af_fleet_runtime::config::HttpEgress::Public,
        package_domains: false,
    };
    let caps = super::build_workspace_capabilities(&declared, &enabled, public_net)
        .expect("enabled MCP server produces workspace capabilities");
    assert_eq!(caps.mcp_servers.len(), 2);
    assert!(super::build_workspace_capabilities(&declared, &[], public_net).is_none());
}

#[test]
fn should_list_only_sendable_sign_ins_in_capabilities() {
    use afd_credential::secrets::Declared;
    use serde_json::json;

    let declared = Declared::with_parts(
        [
            (
                "grafana",
                json!({"token": "tok-1", "host": "randy.grafana.net"}),
            ),
            (
                "gh-dup",
                json!({"token": "tok-dup", "host": "api.github.com"}),
            ),
            ("mcp-only", json!({"token": "tok-mcp"})),
        ],
        [("github", "github")],
    );

    let public_net = crate::policy::Network {
        http_egress: af_fleet_runtime::config::HttpEgress::Public,
        package_domains: false,
    };
    let caps = super::build_workspace_capabilities(&declared, &[], public_net)
        .expect("public egress exposes sendable sign-ins");
    assert_eq!(caps.sign_ins.len(), 3);
    let first = caps.sign_ins.first().expect("github sign-in");
    assert_eq!(first.name, "github");
    assert_eq!(first.hosts, ["api.github.com", "uploads.github.com"]);
    let by_name: std::collections::BTreeMap<&str, &[std::borrow::Cow<'_, str>]> = caps
        .sign_ins
        .iter()
        .skip(1)
        .map(|entry| (entry.name.as_ref(), entry.hosts.as_slice()))
        .collect();
    assert_eq!(
        by_name.get("gh-dup").copied(),
        Some(&[std::borrow::Cow::Borrowed("api.github.com")][..])
    );
    assert_eq!(
        by_name.get("grafana").copied(),
        Some(&[std::borrow::Cow::Borrowed("randy.grafana.net")][..])
    );

    let restricted_net = crate::policy::Network {
        http_egress: af_fleet_runtime::config::HttpEgress::Restricted,
        package_domains: false,
    };
    assert!(
        super::build_workspace_capabilities(&declared, &[], restricted_net).is_none(),
        "restricted egress hides unreachable sign-in hosts"
    );
}

#[test]
fn should_not_deliver_the_pushover_connection() {
    let entries = [
        summary("pushover", Classified::Connection),
        summary("app-pushover", Classified::PlatformKey),
        summary(
            "api-token",
            Classified::CustomSecret {
                host: Some("api.example.com".into()),
                shape: Some(Shape::Token),
            },
        ),
    ];
    let approved: crate::policy::approved::Approved = [
        crate::policy::approved::ApprovedGrant {
            name: "pushover".to_owned(),
            grant_type: grant_type::SECRET.to_owned(),
            scope: None,
        },
        crate::policy::approved::ApprovedGrant {
            name: "app-pushover".to_owned(),
            grant_type: grant_type::SECRET.to_owned(),
            scope: None,
        },
    ]
    .into_iter()
    .collect();
    let names = super::collect_credential_names(
        &approved,
        &BTreeSet::new(),
        &[],
        &entries,
        &Registry::SHIPPED,
    );
    assert_eq!(names, ["api-token"]);
    assert!(!names.contains(&"pushover"));
    assert!(!names.contains(&"app-pushover"));
}
