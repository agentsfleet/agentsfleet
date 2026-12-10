//! Assembling the one value a run hands a runner.
//!
//! Everything below has already been decided somewhere else — the fleet row
//! read, its approved grants read, the provider resolved, the approved names
//! resolved against the vault. This is the assembly, and it is deliberately
//! the only place that knows the whole shape: a second assembler would be a
//! second opinion about what a run is allowed to do.
//!
//! # A run holds exactly what a person approved
//!
//! The approved grants are the one source of names and scope. A credential
//! reaches the run only through the channel a person approved it as: a static
//! secret ships in `secrets_map` only when approved as a secret, and a
//! mintable one is offered only when approved as an integration. A vault entry
//! whose shape changed after its approval is withheld rather than shipped
//! through a channel nobody approved.

use af_wire::policy::{ExecutionPolicy, McpServerPolicy, Mintable};
use afd_api_wire::grant::grant_type;
use afd_credential::provider::Resolved;
use afd_credential::secrets::Declared;
use serde_json::{Map, Value};

use crate::policy::approved::Approved;
use crate::policy::catalog;
use crate::policy::context::{self, Overlay};
use crate::policy::shape::{Network, integration_api_host, network, wire_binding};

/// What one run's policy is assembled from.
///
/// A bundle rather than seven arguments, several of which are borrowed values
/// of related shapes that would compile clean in the wrong order.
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
    /// Whether this run serves a durable task, which stays read-only on the
    /// runner so only the daemon's publisher advances the pull request branch,
    /// and is offered no task tool: a task works its objective and never
    /// starts or steers a task.
    pub durable_task: bool,
    /// Enabled remote HTTPS MCP servers configured on the fleet's workspace.
    pub mcp_servers: &'a [McpServerPolicy<'a>],
}

/// The policy this run runs under.
///
/// # Errors
/// An internal failure when an approved repository scope no longer reads back.
pub fn assemble(inputs: Inputs<'_>) -> crate::Result<ExecutionPolicy<'_>> {
    let binding = inputs.approved.repository_binding()?;
    let statics = approved_statics(inputs.approved, inputs.declared, inputs.mcp_servers);
    let mintable: Vec<Mintable<'_>> = inputs
        .declared
        .mintable()
        .iter()
        .filter(|minted| inputs.approved.holds(&minted.name, grant_type::INTEGRATION))
        .map(|granted| Mintable {
            name: granted.name.as_ref().into(),
            integration: granted.integration.as_ref().into(),
        })
        .collect();
    let mcp_hosts = inputs
        .mcp_servers
        .iter()
        .filter_map(|server| endpoint_host(server.endpoint_url.as_ref()));
    let extra_hosts = mintable
        .iter()
        .filter_map(|minted| integration_api_host(minted.integration.as_ref()))
        .chain(inputs.approved.hosts())
        .chain(mcp_hosts);
    let repair_branch = (!inputs.durable_task)
        .then_some(inputs.repair_branch)
        .flatten();
    let wire = inputs.provider.wire();
    Ok(ExecutionPolicy {
        inference: inputs.provider.inference.clone(),
        model_context_tokens: inputs.provider.context_cap_tokens,
        network_policy: network(inputs.network, &statics, extra_hosts),
        tools: catalog::offered_with_mcp(
            inputs.judged && !inputs.durable_task,
            !inputs.mcp_servers.is_empty(),
        ),
        // The tool bridge needs null when no static credential was approved.
        secrets_map: Some(statics)
            .filter(|statics| !statics.is_empty())
            .map(Value::Object),
        mintable,
        mcp_servers: inputs.mcp_servers.to_vec(),
        provider: wire.provider,
        // The key this run was BILLED against, carried forward rather than
        // re-resolved — there is no second resolution to disagree with.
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

/// Extracts the hostname from a validated `https://` MCP server endpoint URL.
fn endpoint_host(endpoint_url: &str) -> Option<&str> {
    let rest = endpoint_url.strip_prefix("https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    let host = if host_port.starts_with('[') {
        host_port.strip_prefix('[')?.split(']').next()?
    } else {
        host_port.split(':').next()?
    };
    (!host.is_empty()).then_some(host)
}

#[cfg(test)]
mod tests;
