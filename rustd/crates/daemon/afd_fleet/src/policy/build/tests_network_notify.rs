use af_fleet_runtime::config::HttpEgress as Stored;
use af_wire::policy::HttpEgress;
use afd_credential::provider::Dialled;
use afd_credential::secrets::Declared;
use serde_json::json;

use super::{Outcome, inputs, ready};
use crate::policy::approved::Approved;
use crate::policy::build::{Inputs, NotifyReadiness};
use crate::policy::catalog;
use crate::policy::fixture::{KEY, RESOLVED_CAP_TOKENS, provider, resolved_with};
use crate::policy::shape::Network;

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
