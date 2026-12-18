//! The policy every egress suite checks requests under, this crate's and the tools'.
//!
//! Shaped like the `ci-repairer` bundle's run: GitHub minted, Grafana and
//! Elastic static with their own hosts, and the Pushover credential its handler
//! reads for itself. Built from the wire's own types, so a renamed field fails
//! to compile rather than to parse.

use std::time::Duration;

use af_secrets::{FIELD_HOST, FIELD_TOKEN};
use af_wire::policy::{
    ContextBudget, ExecutionPolicy, HttpEgress, Mintable, NetworkPolicy, RepositoryAccess,
    RepositoryBinding,
};
use jiff::Timestamp;
use serde_json::{Map, Value};

use crate::error::Error;
use crate::refusal::Refusal;

/// When every suite's clock starts.
pub const START: Timestamp = Timestamp::constant(1_700_000_000, 0);
/// A minted token's lifetime.
pub const TOKEN_LIFETIME: Duration = Duration::from_hours(1);
/// The run every suite's guard belongs to.
pub const RUN_ID: &str = "run-1";
/// The bound repository.
pub const REPOSITORY: &str = "acme/widgets";
/// The branch the daemon named.
pub const BRANCH: &str = "agentsfleet-repair/run-41";
/// The binding's base.
pub const BASE: &str = "dev";
/// GitHub's API host.
pub const GITHUB: &str = "api.github.com";
/// The Grafana host, which its static credential names.
pub const GRAFANA: &str = "demo-grafana.internal";
/// The Elastic host.
pub const ELASTIC: &str = "demo.es.example";
/// The Grafana token.
pub const GRAFANA_TOKEN: &str = "glsa_live_token";
/// Pushover's host.
pub const PUSHOVER: &str = "api.pushover.net";
/// The Pushover application token.
pub const PUSHOVER_TOKEN: &str = "po_app_token";
/// The Pushover recipient.
pub const PUSHOVER_USER: &str = "po_user_key";

/// The minted credential, and the integration it is minted for.
const GITHUB_CREDENTIAL: &str = "github";

/// The policy every suite checks requests under.
#[must_use]
pub fn policy() -> ExecutionPolicy<'static> {
    ExecutionPolicy {
        inference: None,
        model_context_tokens: 0,
        network_policy: NetworkPolicy {
            http_egress: HttpEgress::Public,
            package_manager_domains: false,
        },
        tools: Vec::new(),
        secrets_map: Some(secrets()),
        mintable: vec![Mintable {
            name: GITHUB_CREDENTIAL.into(),
            integration: GITHUB_CREDENTIAL.into(),
            allowed_hosts: vec!["api.github.com".into(), "uploads.github.com".into()],
        }],
        mcp_servers: Vec::new(),
        provider: "anthropic".into(),
        api_key: "sk-test".into(),
        inference_host: "api.anthropic.com".into(),
        base_url: None,
        repository_binding: Some(RepositoryBinding {
            repositories: vec![REPOSITORY.into()],
            access: RepositoryAccess::Write,
            bases: std::collections::BTreeMap::from([(REPOSITORY.into(), BASE.into())]),
            repair_branch: Some(BRANCH.into()),
        }),
        context: ContextBudget {
            tool_window: 8,
            memory_checkpoint_every: 0,
            stage_chunk_threshold: 0.8,
            model: "m".into(),
            context_cap_tokens: 0,
        },
    }
}

/// `secrets_map`: Grafana and Elastic bound to their hosts, one credential
/// bound to none, and Pushover's two fields.
fn secrets() -> Value {
    let credentials = [
        (
            "grafana",
            credential(&[(FIELD_TOKEN, GRAFANA_TOKEN), (FIELD_HOST, GRAFANA)]),
        ),
        (
            "elastic",
            serde_json::json!({
                "headers": { "X-API-Key": "es_live_key" },
                "host": ELASTIC,
            }),
        ),
        ("unbound", credential(&[(FIELD_TOKEN, "no_host_token")])),
        (
            "pushover",
            credential(&[(FIELD_TOKEN, PUSHOVER_TOKEN), ("user", PUSHOVER_USER)]),
        ),
    ];
    Value::Object(
        credentials
            .into_iter()
            .map(|(name, fields)| (name.to_owned(), fields))
            .collect(),
    )
}

fn credential(fields: &[(&str, &str)]) -> Value {
    Value::Object(
        fields
            .iter()
            .map(|(field, value)| ((*field).to_owned(), Value::from(*value)))
            .collect::<Map<String, Value>>(),
    )
}

/// A refusal as a suite compares it: which one it is, and the sentence the
/// model reads.
pub type Shown = (Option<Refusal>, String);

/// How `error` shows to the model.
#[must_use]
pub fn shown(error: &Error) -> Shown {
    (error.refusal(), error.detail())
}
