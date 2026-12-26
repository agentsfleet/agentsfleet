//! Policy assembly from a fleet's row, allowed workspace credentials, and checkout repositories.

use std::borrow::Cow;

use af_fleet_runtime::config::{Access, HttpEgress as Stored, RepositoryBinding};
use af_wire::policy::{ExecutionPolicy, HttpEgress};
use afd_credential::provider::Resolved;
use afd_credential::secrets::Declared;
use serde_json::json;

use super::{Inputs, NotifyReadiness, assemble};
use crate::policy::catalog;
use crate::policy::context::ToolWindows;
use crate::policy::fixture::provider;
use crate::policy::shape::Network;

#[path = "tests_network_notify.rs"]
mod network_notify;

type Outcome = Result<(), Box<dyn std::error::Error>>;

fn inputs<'a>(declared: &'a Declared, provider: &'a Resolved) -> Inputs<'a> {
    Inputs {
        network: Network {
            http_egress: Stored::Restricted,
            package_domains: false,
        },
        declared,
        repository_binding: None,
        provider,
        repair_branch: None,
        windows: ToolWindows::default(),
        judged: false,
        durable_task: false,
        mcp_servers: &[],
        notify: NotifyReadiness::default(),
    }
}

fn ready(inputs: Inputs<'_>) -> Result<ExecutionPolicy<'_>, Box<dyn std::error::Error>> {
    Ok(assemble(inputs)?)
}

#[test]
fn a_bare_fleet_holds_the_catalog_and_no_secret() -> Outcome {
    let (declared, resolved) = (Declared::default(), provider(None));
    let policy = ready(inputs(&declared, &resolved))?;

    assert_eq!(policy.tools, catalog::offered(false));
    assert_eq!(policy.tools.len(), 32);
    assert!(policy.secrets_map.is_none());
    assert_eq!(policy.mintable, [] as [af_wire::policy::Mintable<'_>; 0]);
    assert!(policy.repository_binding.is_none());
    assert_eq!(policy.network_policy.http_egress, HttpEgress::Restricted);
    Ok(())
}

#[test]
fn a_task_run_is_offered_no_task_tool() -> Outcome {
    let (declared, resolved) = (Declared::default(), provider(None));
    let judged = |durable_task| {
        ready(Inputs {
            judged: true,
            durable_task,
            ..inputs(&declared, &resolved)
        })
    };
    let offers =
        |policy: &ExecutionPolicy<'_>, name: &str| policy.tools.iter().any(|tool| tool == name);

    let task = judged(true)?;
    let chat = judged(false)?;

    assert!(!offers(&task, "task_start"), "{:?}", task.tools);
    assert!(!offers(&task, "task_input"), "{:?}", task.tools);
    assert_eq!(task.tools, catalog::offered(false));
    assert!(offers(&chat, "task_start"), "{:?}", chat.tools);
    assert!(offers(&chat, "task_input"), "{:?}", chat.tools);
    Ok(())
}

#[test]
fn workspace_secrets_and_connected_apps_ship_directly_into_policy() -> Outcome {
    let declared = Declared::with_parts(
        [("sentry", json!({"token": "s", "host": "sentry.io"}))],
        [("github", "github"), ("zoho", "zoho")],
    );
    let resolved = provider(None);
    let policy = ready(inputs(&declared, &resolved))?;

    assert_eq!(
        policy.secrets_map,
        Some(json!({"sentry": {"token": "s", "host": "sentry.io"}}))
    );
    let names: Vec<&str> = policy.mintable.iter().map(|m| m.name.as_ref()).collect();
    assert_eq!(names, ["github", "zoho"]);
    Ok(())
}

#[test]
fn configured_checkout_repositories_populate_repository_binding_and_repair_branch() -> Outcome {
    let binding = RepositoryBinding::from_configured_with_origins(
        [(
            "github".to_owned(),
            "acme/payments".to_owned(),
            Some("main".to_owned()),
            None,
        )],
        Access::Write,
    )
    .ok_or("configured binding")?;
    let declared = Declared::with_parts([], [("github", "github")]);
    let resolved = provider(None);

    let chat_policy = ready(Inputs {
        repository_binding: Some(&binding),
        repair_branch: Some("agentsfleet-repair/evt-1"),
        ..inputs(&declared, &resolved)
    })?;
    let wire_binding = chat_policy
        .repository_binding
        .as_ref()
        .ok_or("repository binding expected")?;
    assert_eq!(wire_binding.repositories, vec!["acme/payments"]);
    assert_eq!(
        wire_binding.repair_branch.as_deref(),
        Some("agentsfleet-repair/evt-1")
    );

    // Durable task runs omit the repair branch so only the daemon's publisher
    // advances the pull request branch.
    let task_policy = ready(Inputs {
        repository_binding: Some(&binding),
        repair_branch: Some("agentsfleet-repair/evt-1"),
        durable_task: true,
        ..inputs(&declared, &resolved)
    })?;
    assert_eq!(
        task_policy
            .repository_binding
            .as_ref()
            .and_then(|binding| binding.repair_branch.as_deref()),
        None
    );
    Ok(())
}

#[test]
fn should_admit_egress_by_three_postures_only() -> Outcome {
    let declared = Declared::with_parts(
        [("grafana", json!({"token": "g", "host": "grafana.internal"}))],
        [("github", "github")],
    );
    let resolved = provider(None);
    let policy = ready(Inputs {
        network: Network {
            http_egress: Stored::Public,
            package_domains: true,
        },
        ..inputs(&declared, &resolved)
    })?;

    assert_eq!(policy.network_policy.http_egress, HttpEgress::Public);
    assert!(policy.network_policy.package_manager_domains);
    Ok(())
}

#[test]
fn should_offer_tool_search_and_carry_mcp_secrets() -> Outcome {
    let declared = Declared::with_parts([("sentry-tok", json!({"token": "sntryu_abc"}))], []);
    let resolved = provider(None);
    let mcp = [af_wire::policy::McpServerPolicy {
        slug: Cow::Borrowed("sentry"),
        endpoint_url: Cow::Borrowed("https://mcp.sentry.dev/mcp"),
        auth_kind: Cow::Borrowed("bearer_secret"),
        secret_name: Some(Cow::Borrowed("sentry-tok")),
        auth_header: None,
    }];
    let policy = ready(Inputs {
        mcp_servers: &mcp,
        ..inputs(&declared, &resolved)
    })?;

    assert!(policy.tools.iter().any(|t| t.as_ref() == "tool_search"));
    assert_eq!(policy.network_policy.http_egress, HttpEgress::Restricted);
    assert_eq!(policy.mcp_servers.len(), 1);
    assert_eq!(
        policy.secrets_map,
        Some(json!({"sentry-tok": {"token": "sntryu_abc"}}))
    );
    Ok(())
}
