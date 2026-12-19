//! Assembling the one value a run hands a runner.
//!
//! Everything below has already been decided somewhere else — the fleet row
//! read, its approved grants read, the provider resolved, the approved names
//! resolved against the vault. This is the assembly, and it is deliberately
//! the only place that knows the whole shape: a second assembler would be a
//! second opinion about what a run is allowed to do.

use af_wire::policy::{ExecutionPolicy, McpServerPolicy, Mintable};
use afd_api_wire::grant::grant_type;
use afd_credential::provider::Resolved;
use afd_credential::secrets::Declared;
use serde_json::{Map, Value};

use crate::policy::approved::Approved;
use crate::policy::catalog;
use crate::policy::context::{self, Overlay};
use crate::policy::shape::{Network, network, wire_binding};

/// Whether the two prerequisites for offering the `notify` tool hold.
#[derive(Debug, Clone, Copy, Default)]
pub struct NotifyReadiness {
    /// Whether the workspace holds a valid `pushover` connection.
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
    /// The grants a person approved for the fleet.
    pub approved: &'a Approved,
    /// The approved names the vault answered with, already split by channel.
    pub declared: &'a Declared,
    /// The provider this run was billed against.
    pub provider: &'a Resolved,
    /// The branch a write-bound run may author on, when one was authorised.
    pub repair_branch: Option<&'a str>,
    /// The deployment's tool-window tiers.
    pub windows: context::ToolWindows,
    /// Whether the run can be judged: the runner is task-capable and the run
    /// carries a decision profile, so it may start and join durable tasks.
    pub judged: bool,
    /// Whether this run serves a durable task.
    pub durable_task: bool,
    /// Enabled remote HTTPS MCP servers configured on the fleet's workspace.
    pub mcp_servers: &'a [McpServerPolicy<'a>],
    /// Whether `notify` can be offered on this run.
    pub notify: NotifyReadiness,
}

/// The policy this run runs under.
///
/// # Errors
/// An internal failure when an approved repository scope no longer reads back.
pub fn assemble(inputs: Inputs<'_>) -> crate::Result<ExecutionPolicy<'_>> {
    let binding = inputs.approved.repository_binding()?;
    let statics = approved_statics(inputs.approved, inputs.declared, inputs.mcp_servers);
    let mintable = approved_mintables(inputs.approved, inputs.declared);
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
        // The tool bridge needs null when no static credential was approved.
        secrets_map: Some(statics)
            .filter(|statics| !statics.is_empty())
            .map(Value::Object),
        mintable,
        mcp_servers: inputs.mcp_servers.to_vec(),
        provider: wire.provider,
        api_key: inputs.provider.api_key().expose().into(),
        inference_host: wire.inference_host.into(),
        base_url: wire.base_url.map(Into::into),
        repository_binding: binding
            .as_ref()
            .map(|bound| wire_binding(bound, repair_branch)),
        context: context::resolve(Overlay {
            cap_tokens: inputs.provider.context_cap_tokens,
            model: &inputs.provider.model,
            windows: inputs.windows,
        }),
    })
}

fn approved_mintables<'a>(approved: &Approved, declared: &'a Declared) -> Vec<Mintable<'a>> {
    declared
        .mintable()
        .iter()
        .filter(|minted| approved.holds(&minted.name, grant_type::INTEGRATION))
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

/// The stored values of credentials approved as secrets or referenced by an enabled MCP server.
fn approved_statics(
    approved: &Approved,
    declared: &Declared,
    mcp_servers: &[McpServerPolicy<'_>],
) -> Map<String, Value> {
    declared
        .secrets_map()
        .iter()
        .filter(|(name, _stored)| {
            approved.holds(name, grant_type::SECRET)
                || mcp_servers
                    .iter()
                    .any(|server| server.secret_name.as_deref() == Some(name.as_str()))
        })
        .map(|(name, stored)| (name.clone(), stored.clone()))
        .collect()
}

#[cfg(test)]
mod tests;
