//! Delivery policy tests: branches, kind-based credential filtering, restrictions, and MCP.
#![expect(clippy::expect_used, reason = "tests assert preconditions loudly")]

use std::collections::BTreeSet;

use super::RunService;
use af_core::repair;
use af_fleet_runtime::config::{Access, RepositoryBinding};
use af_secrets::Shape;
use afd_credential::secrets::Registry;
use afd_vault::{Classified, SecretSummary};

use crate::policy::access::Restrictions;

fn binding(access: Access) -> RepositoryBinding {
    let base = (access == Access::Write).then(|| "main".to_owned());
    RepositoryBinding::from_configured([("acme/widgets".to_owned(), base)], access)
        .expect("configured binding")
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
        RunService::repair_branch(MINTED_EVENT, Some(&binding(Access::Read))),
        None
    );
    assert!(RunService::repair_branch(MINTED_EVENT, Some(&binding(Access::Write))).is_some());
}

#[test]
fn the_branch_names_the_event_and_carries_nothing_else() {
    let write = binding(Access::Write);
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
    let write = binding(Access::Write);
    assert_ne!(
        RunService::repair_branch(MINTED_EVENT, Some(&write)),
        RunService::repair_branch(NEXT_MINTED_EVENT, Some(&write))
    );
}

#[cfg(feature = "test-util")]
#[tokio::test]
async fn unread_restrictions_are_raised_and_nothing_is_issued() {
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

    let fault = delivered
        .err()
        .expect("the restrictions read meets the outage");
    assert!(fault.is_datastore_unavailable(), "{fault}");
    assert_eq!(emitted, 0, "nothing is issued without reading restrictions");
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
    assert_eq!(
        super::collect_credential_names(
            &Restrictions::none(),
            &[],
            &BTreeSet::new(),
            &entries,
            &Registry::SHIPPED,
        ),
        ["manual-token"]
    );
}

#[test]
fn should_deliver_all_unrestricted_workspace_apps_including_github_and_host_bound_secrets() {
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
    assert_eq!(
        super::collect_credential_names(
            &Restrictions::none(),
            &[],
            &BTreeSet::new(),
            &entries,
            &Registry::SHIPPED,
        ),
        ["stripe", "linear", "github"]
    );

    // Restricting `github` or `stripe` removes only that resource on that fleet.
    let restricted = Restrictions::from_parts(["github"], std::iter::empty::<&str>());
    assert_eq!(
        super::collect_credential_names(
            &restricted,
            &[],
            &BTreeSet::new(),
            &entries,
            &Registry::SHIPPED,
        ),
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

    let restrictions = Restrictions::from_parts(["restricted-secret"], std::iter::empty::<&str>());
    let entries = [
        summary(
            "restricted-secret",
            Classified::CustomSecret {
                host: Some("api.restricted.example".into()),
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
    let hosted_mcp = super::hosted_mcp_allowed(&enabled);
    assert_eq!(
        super::collect_credential_names(
            &restrictions,
            &enabled,
            &hosted_mcp,
            &entries,
            &Registry::SHIPPED,
        ),
        ["docs-token", "notion-mcp"]
    );
    assert!(hosted_mcp.contains("notion-mcp"));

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
    let declared = afd_credential::secrets::Declared::with_parts(
        [
            (
                "grafana",
                serde_json::json!({"token": "tok-1", "host": "randy.grafana.net"}),
            ),
            (
                "gh-dup",
                serde_json::json!({"token": "tok-dup", "host": "api.github.com"}),
            ),
            ("mcp-only", serde_json::json!({"token": "tok-mcp"})),
        ],
        [("github", "github")],
    );
    let net = |http_egress| crate::policy::Network {
        http_egress,
        package_domains: false,
    };
    let caps = super::build_workspace_capabilities(
        &declared,
        &[],
        net(af_fleet_runtime::config::HttpEgress::Public),
    )
    .expect("public egress exposes sendable sign-ins");
    let mut entries: Vec<(&str, Vec<&str>)> = caps
        .sign_ins
        .iter()
        .map(|s| (s.name.as_ref(), s.hosts.iter().map(AsRef::as_ref).collect()))
        .collect();
    entries.sort_by_key(|(name, _)| *name);
    assert_eq!(
        entries,
        [
            ("gh-dup", vec!["api.github.com"]),
            ("github", vec!["api.github.com", "uploads.github.com"]),
            ("grafana", vec!["randy.grafana.net"]),
        ]
    );
    assert!(
        super::build_workspace_capabilities(
            &declared,
            &[],
            net(af_fleet_runtime::config::HttpEgress::Restricted)
        )
        .is_none(),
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
    let names = super::collect_credential_names(
        &Restrictions::none(),
        &[],
        &BTreeSet::new(),
        &entries,
        &Registry::SHIPPED,
    );
    assert_eq!(names, ["api-token"]);
    assert!(!names.contains(&"pushover"));
    assert!(!names.contains(&"app-pushover"));
}

#[test]
fn event_repository_accepts_github_digests_and_rejects_non_github_or_malformed() {
    assert_eq!(
        super::event_repository("github-app", r#"{"repo":"acme/widgets"}"#).as_deref(),
        Some("acme/widgets")
    );
    assert_eq!(
        super::event_repository(
            "webhook:github",
            r#"{"repository":{"full_name":"acme/widgets.rs"}}"#
        )
        .as_deref(),
        Some("acme/widgets.rs")
    );
    assert_eq!(
        super::event_repository("webhook:stripe", r#"{"repository":"gitlab-org/svc"}"#),
        None
    );
    for bad in [
        r#"{"repo":"https://github.com/acme/widgets"}"#,
        r#"{"repo":"acme/sub/widgets"}"#,
        r#"{"repo":"../widgets"}"#,
        r#"{"repo":"acme/bad repo"}"#,
        r#"{"repo":"noslash"}"#,
    ] {
        assert_eq!(super::event_repository("github-app", bad), None);
    }
    let long = format!(r#"{{"repo":"acme/{}"}}"#, "a".repeat(260));
    assert_eq!(super::event_repository("github-app", &long), None);
}
