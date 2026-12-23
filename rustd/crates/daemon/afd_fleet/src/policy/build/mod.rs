//! Assembling the one value a run hands a runner.
//!
//! Everything below has already been decided somewhere else — the fleet row
//! read, its per-fleet restrictions applied, its checkout repositories projected,
//! the provider resolved, and the allowed workspace credentials opened from the
//! vault. This is the single assembly seam.

use af_fleet_runtime::config::RepositoryBinding;
use af_wire::policy::{ExecutionPolicy, McpServerPolicy, Mintable};
use afd_credential::provider::Resolved;
use afd_credential::secrets::Declared;
use serde_json::{Map, Value};

use crate::policy::catalog;
use crate::policy::context::{self, Overlay};
use crate::policy::shape::{Network, network, wire_binding};

/// Whether the two prerequisites for offering the `notify` tool hold.
#[derive(Debug, Clone, Copy, Default)]
pub struct NotifyReadiness {
    /// Whether the workspace holds a valid unrestricted `pushover` connection.
    pub pushover_connected: bool,
    /// Whether the deployment has configured `app-pushover` in the system workspace.
    pub notify_configured: bool,
}

impl NotifyReadiness {
    /// Both halves must hold before the run is offered `notify`.
    #[must_use]
    pub const fn available(self) -> bool {
        self.pushover_connected && self.notify_configured
    }
}

/// What one run's policy is assembled from.
#[derive(Debug, Clone, Copy)]
pub struct Inputs<'a> {
    /// The fleet row's two network toggles.
    pub network: Network,
    /// The allowed workspace credentials opened from the vault, split by channel.
    pub declared: &'a Declared,
    /// Checkout repositories configured for this fleet (plus any task/event repo),
    /// when GitHub is connected and not restricted on this fleet.
    pub repository_binding: Option<&'a RepositoryBinding>,
    /// The provider this run was billed against.
    pub provider: &'a Resolved,
    /// The branch a write run may author on, when checkout repositories are present.
    pub repair_branch: Option<&'a str>,
    /// The deployment's tool-window tiers.
    pub windows: context::ToolWindows,
    /// Whether the run can be judged: the runner is task-capable and the run
    /// carries a decision profile, so it may start and join durable tasks.
    pub judged: bool,
    /// Whether this run serves a durable task.
    pub durable_task: bool,
    /// Enabled remote HTTPS MCP servers available to this fleet.
    pub mcp_servers: &'a [McpServerPolicy<'a>],
    /// Whether `notify` can be offered on this run.
    pub notify: NotifyReadiness,
}

/// The policy this run runs under.
///
/// # Errors
/// Reserved for future assembly refusals; currently infallible over validated inputs.
pub fn assemble(inputs: Inputs<'_>) -> crate::Result<ExecutionPolicy<'_>> {
    let statics: Map<String, Value> = inputs
        .declared
        .secrets_map()
        .iter()
        .map(|(name, stored)| (name.clone(), stored.clone()))
        .collect();
    let mintable = build_mintable(inputs.declared);
    let repair_branch = (!inputs.durable_task)
        .then_some(inputs.repair_branch)
        .flatten();
    let wire = inputs.provider.wire();
    Ok(ExecutionPolicy {
        inference: inputs.provider.inference.clone(),
        model_context_tokens: inputs.provider.context_cap_tokens,
        network_policy: network(inputs.network),
        tools: catalog::offered_for(
            inputs.judged && !inputs.durable_task,
            !inputs.mcp_servers.is_empty(),
            inputs.notify.available(),
        ),
        secrets_map: Some(statics)
            .filter(|statics| !statics.is_empty())
            .map(Value::Object),
        mintable,
        mcp_servers: inputs.mcp_servers.to_vec(),
        provider: wire.provider,
        api_key: inputs.provider.api_key().expose().into(),
        inference_host: wire.inference_host.into(),
        base_url: wire.base_url.map(Into::into),
        repository_binding: inputs
            .repository_binding
            .map(|bound| wire_binding(bound, repair_branch)),
        context: context::resolve(Overlay {
            cap_tokens: inputs.provider.context_cap_tokens,
            model: &inputs.provider.model,
            windows: inputs.windows,
        }),
    })
}

fn build_mintable(declared: &Declared) -> Vec<Mintable<'_>> {
    declared
        .mintable()
        .iter()
        .map(|granted| Mintable {
            name: granted.name.as_ref().into(),
            integration: granted.integration.as_ref().into(),
            allowed_hosts: granted
                .allowed_hosts
                .iter()
                .map(|host| host.as_ref().into())
                .collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests;
