//! Policy assembly from a fleet's row and approved grants, and its refusals.

use std::borrow::Cow;

use af_fleet_runtime::config::HttpEgress as Stored;
use af_wire::policy::{ExecutionPolicy, HttpEgress};
use afd_credential::provider::{Dialled, Resolved};
use afd_credential::secrets::Declared;
use serde_json::json;

use super::{Inputs, NotifyReadiness, assemble};
use crate::policy::approved::Approved;
use crate::policy::catalog;
use crate::policy::context::ToolWindows;
use crate::policy::fixture::{KEY, RESOLVED_CAP_TOKENS, approved, provider, resolved_with};
use crate::policy::shape::Network;

type Outcome = Result<(), Box<dyn std::error::Error>>;

const READ_SCOPE: &str = r#"{"repositories":["acme/widgets"],"access":"read"}"#;
const WRITE_SCOPE: &str = r#"{"repositories":["acme/payments"],"access":"write","base":"main"}"#;

/// The inputs a restricted fleet's run assembles from, not judged.
fn inputs<'a>(
    approved: &'a Approved,
    declared: &'a Declared,
    provider: &'a Resolved,
) -> Inputs<'a> {
    Inputs {
        network: Network::default(),
        approved,
        declared,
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
    let (approved, declared, resolved) = (Approved::none(), Declared::default(), provider(None));
    let policy = ready(inputs(&approved, &declared, &resolved))?;

    assert_eq!(policy.tools, catalog::offered(false));
    assert_eq!(policy.tools.len(), 32);
    // `null` tells the tool bridge nothing was approved; `{}` would claim
    // something was and resolved to nothing.
    assert!(policy.secrets_map.is_none());
    assert_eq!(policy.mintable, [] as [af_wire::policy::Mintable<'_>; 0]);
    assert!(policy.repository_binding.is_none());
    assert_eq!(policy.network_policy.http_egress, HttpEgress::Restricted);
    Ok(())
}

// Value: protects=a task's own run never starts or steers a task, while a
// judged chat run keeps both task tools; fails_when=the policy offers the
// task tools by judgement alone, or withholds them from a chat run;
// seam=the one policy assembler.
#[test]
fn a_task_run_is_offered_no_task_tool() -> Outcome {
    let (approved, declared, resolved) = (Approved::none(), Declared::default(), provider(None));
    let judged = |durable_task| {
        ready(Inputs {
            judged: true,
            durable_task,
            ..inputs(&approved, &declared, &resolved)
        })
    };
    let offers =
        |policy: &ExecutionPolicy<'_>, name: &str| policy.tools.iter().any(|tool| tool == name);

    let task = judged(true)?;
    let chat = judged(false)?;

    assert!(!offers(&task, "task_start"), "{:?}", task.tools);
    assert!(!offers(&task, "task_input"), "{:?}", task.tools);
    assert_eq!(
        task.tools,
        catalog::offered(false),
        "only the task tools go"
    );
    assert!(offers(&chat, "task_start"), "{:?}", chat.tools);
    assert!(offers(&chat, "task_input"), "{:?}", chat.tools);
    Ok(())
}

#[test]
fn an_approved_secret_ships_without_bypassing_restricted_egress() -> Outcome {
    let approved = approved(&["sentry"], &[], None);
    let declared = Declared::with_parts(
        [
            ("sentry", json!({"token": "s", "host": "sentry.io"})),
            ("stripe", json!({"token": "k", "host": "api.stripe.com"})),
        ],
        [],
    );
    let resolved = provider(None);
    let policy = ready(inputs(&approved, &declared, &resolved))?;

    assert_eq!(
        policy.secrets_map,
        Some(json!({"sentry": {"token": "s", "host": "sentry.io"}}))
    );
    Ok(())
}

#[test]
fn a_credential_approved_through_another_channel_is_withheld() -> Outcome {
    // The vault entry changed shape after its approval: a secret approved as
    // an integration, and a connector handle approved as a secret.
    let approved = approved(&["linear"], &["sentry"], None);
    let declared = Declared::with_parts(
        [("sentry", json!({"token": "s", "host": "sentry.io"}))],
        [("linear", "linear")],
    );
    let resolved = provider(None);
    let policy = ready(inputs(&approved, &declared, &resolved))?;

    assert!(policy.secrets_map.is_none());
    assert_eq!(policy.mintable, [] as [af_wire::policy::Mintable<'_>; 0]);
    Ok(())
}

#[test]
fn an_approved_integration_is_offered_to_mint() -> Outcome {
    let approved = approved(&[], &["zoho"], None);
    let declared = Declared::with_parts([], [("zoho", "zoho")]);
    let resolved = provider(None);
    let policy = ready(inputs(&approved, &declared, &resolved))?;

    let [minted] = policy.mintable.as_slice() else {
        return Err(format!("one mint, got {:?}", policy.mintable).into());
    };
    assert_eq!(minted.name, "zoho");
    assert_eq!(minted.integration, "zoho");
    // The grant permits the mint; it never ships a value to stand in for one.
    assert!(policy.secrets_map.is_none());
    Ok(())
}

#[test]
fn an_approved_github_scope_binds_the_repository_and_its_api_host() -> Outcome {
    let approved = approved(&[], &[], Some(READ_SCOPE));
    let declared = Declared::with_parts([], [("github", "github")]);
    let resolved = provider(None);
    let policy = ready(inputs(&approved, &declared, &resolved))?;

    let binding = policy
        .repository_binding
        .as_ref()
        .ok_or("an approved scope reaches the run")?;
    assert_eq!(binding.repositories, vec!["acme/widgets"]);
    assert!(binding.bases.is_empty());
    assert_eq!(binding.repair_branch, None);
    Ok(())
}

#[test]
fn a_write_scope_carries_its_repair_branch_except_on_durable_task_runs() -> Outcome {
    let approved = approved(&[], &[], Some(WRITE_SCOPE));
    let (declared, resolved) = (Declared::default(), provider(None));

    let chat_policy = ready(Inputs {
        repair_branch: Some("agentsfleet-repair/evt-1"),
        ..inputs(&approved, &declared, &resolved)
    })?;
    assert_eq!(
        chat_policy
            .repository_binding
            .as_ref()
            .and_then(|binding| binding.repair_branch.as_deref()),
        Some("agentsfleet-repair/evt-1")
    );

    // Durable task runs omit the repair branch so only the daemon's publisher
    // advances the pull request branch.
    let task_policy = ready(Inputs {
        repair_branch: Some("agentsfleet-repair/evt-1"),
        durable_task: true,
        ..inputs(&approved, &declared, &resolved)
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
    let approved = approved(&["grafana"], &["github"], Some(READ_SCOPE));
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
        ..inputs(&approved, &declared, &resolved)
    })?;

    assert_eq!(policy.network_policy.http_egress, HttpEgress::Public);
    assert!(policy.network_policy.package_manager_domains);
    Ok(())
}

#[test]
fn should_offer_tool_search_and_fail_mcp_hosts_when_allow_all_is_off() -> Outcome {
    let approved = approved(&[], &[], None);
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
        ..inputs(&approved, &declared, &resolved)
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

#[test]
fn integration_connected_workspace_apps_work_without_approval_card() -> Outcome {
    let declared = Declared::with_parts(
        [],
        [("github", "github"), ("linear", "linear"), ("jira", "jira")],
    );
    let effective = Approved::none().with_workspace_defaults(
        &std::collections::BTreeSet::new(),
        &declared,
        &afd_credential::secrets::Registry::SHIPPED,
    );
    let resolved = provider(None);
    let policy = ready(inputs(&effective, &declared, &resolved))?;

    let names: Vec<&str> = policy.mintable.iter().map(|m| m.name.as_ref()).collect();
    assert_eq!(names, ["linear", "jira"]);
    Ok(())
}

#[test]
fn integration_per_fleet_revoke_overrides_workspace_connection() -> Outcome {
    let declared = Declared::with_parts(
        [("grafana", json!({"token": "g", "host": "grafana.internal"}))],
        [("linear", "linear"), ("jira", "jira")],
    );
    let revoked = std::collections::BTreeSet::from(["linear".to_owned(), "grafana".to_owned()]);
    let fleet_a = Approved::none().with_workspace_defaults(
        &revoked,
        &declared,
        &afd_credential::secrets::Registry::SHIPPED,
    );
    let fleet_b = Approved::none().with_workspace_defaults(
        &std::collections::BTreeSet::new(),
        &declared,
        &afd_credential::secrets::Registry::SHIPPED,
    );
    let resolved = provider(None);

    let policy_a = ready(inputs(&fleet_a, &declared, &resolved))?;
    let policy_b = ready(inputs(&fleet_b, &declared, &resolved))?;

    assert_eq!(
        policy_a
            .mintable
            .iter()
            .map(|m| m.name.as_ref())
            .collect::<Vec<_>>(),
        ["jira"]
    );
    assert!(policy_a.secrets_map.is_none());
    assert_eq!(
        policy_b
            .mintable
            .iter()
            .map(|m| m.name.as_ref())
            .collect::<Vec<_>>(),
        ["linear", "jira"]
    );
    assert!(policy_b.secrets_map.is_some());
    Ok(())
}

#[test]
fn integration_static_secret_works_without_approval_card() -> Outcome {
    let declared = Declared::with_parts(
        [(
            "squirrel-stash",
            json!({"token": "acorn-secret", "host": "vault.squirrel.test"}),
        )],
        [],
    );
    let effective = Approved::none().with_workspace_defaults(
        &std::collections::BTreeSet::new(),
        &declared,
        &afd_credential::secrets::Registry::SHIPPED,
    );
    let resolved = provider(None);
    let policy = ready(inputs(&effective, &declared, &resolved))?;

    assert_eq!(
        policy.secrets_map,
        Some(json!({"squirrel-stash": {"token": "acorn-secret", "host": "vault.squirrel.test"}}))
    );
    Ok(())
}

#[test]
fn an_unreadable_approved_scope_fails_the_run_permanently() -> Outcome {
    let approved = approved(&[], &[], Some(r#"{"access":"read"}"#));
    let (declared, resolved) = (Declared::default(), provider(None));

    let Err(refused) = assemble(inputs(&approved, &declared, &resolved)) else {
        return Err("a half-declared scope binds nothing".into());
    };
    assert_eq!(
        refused.code(),
        af_core::error_code::INTERNAL_OPERATION_FAILED
    );
    Ok(())
}

#[test]
fn a_person_opened_network_reaches_the_run() -> Outcome {
    let (approved, declared, resolved) = (Approved::none(), Declared::default(), provider(None));
    let policy = ready(Inputs {
        network: Network {
            http_egress: Stored::Public,
            package_domains: true,
        },
        ..inputs(&approved, &declared, &resolved)
    })?;

    assert_eq!(policy.network_policy.http_egress, HttpEgress::Public);
    assert!(policy.network_policy.package_manager_domains);
    Ok(())
}

#[test]
fn the_key_on_the_wire_is_the_key_that_was_billed() -> Outcome {
    // Carried forward from the resolution the money gates priced, never
    // re-resolved — so there is no second lookup to disagree with the
    // provider the tenant was charged for.
    let (approved, declared, resolved) = (Approved::none(), Declared::default(), provider(None));
    let policy = ready(inputs(&approved, &declared, &resolved))?;

    assert_eq!(policy.api_key, KEY);
    assert_eq!(policy.provider, "anthropic");
    assert_eq!(policy.base_url, None);
    assert_eq!(policy.inference_host, "");
    Ok(())
}

#[test]
fn a_configured_endpoint_reaches_the_wire_with_its_provider() -> Outcome {
    let resolved = provider(Some(Dialled {
        base_url: "https://vllm.corp/v1".into(),
        inference_host: "vllm.corp".into(),
    }));
    let (approved, declared) = (Approved::none(), Declared::default());
    let policy = ready(inputs(&approved, &declared, &resolved))?;

    assert_eq!(policy.provider, "anthropic");
    assert_eq!(policy.base_url.as_deref(), Some("https://vllm.corp/v1"));
    assert_eq!(policy.inference_host, "vllm.corp");
    Ok(())
}

#[test]
fn the_context_budget_comes_from_the_resolved_model() -> Outcome {
    let resolved = resolved_with("resolved-model", RESOLVED_CAP_TOKENS, None);
    let (approved, declared) = (Approved::none(), Declared::default());
    let policy = ready(inputs(&approved, &declared, &resolved))?;

    assert_eq!(policy.context.model, "resolved-model");
    assert_eq!(policy.context.context_cap_tokens, RESOLVED_CAP_TOKENS);
    assert_eq!(
        serde_json::to_value(&policy)?.get("model_context_tokens"),
        Some(&json!(RESOLVED_CAP_TOKENS))
    );
    Ok(())
}

#[test]
fn should_offer_notify_only_when_connected_and_configured() -> Outcome {
    let (approved, declared, resolved) = (Approved::none(), Declared::default(), provider(None));
    for (connected, configured, expected) in [
        (false, false, false),
        (true, false, false),
        (false, true, false),
        (true, true, true),
    ] {
        let policy = ready(Inputs {
            notify: NotifyReadiness {
                pushover_connected: connected,
                notify_configured: configured,
            },
            ..inputs(&approved, &declared, &resolved)
        })?;
        let offered = policy.tools.iter().any(|tool| tool == catalog::NOTIFY);
        assert_eq!(
            offered, expected,
            "connected={connected}, configured={configured}"
        );
    }
    Ok(())
}
