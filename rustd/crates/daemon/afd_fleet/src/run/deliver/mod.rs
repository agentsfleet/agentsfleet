//! The delivery half: what an assignment that passes its start check becomes.

mod select;

use std::collections::BTreeSet;
use std::time::Instant;

use af_core::id::Uuid7;
use af_core::repair;
use af_core::turn::label;
use af_fleet_runtime::config::{Access, RepositoryBinding};
use af_wire::run::RunPayload;
use afd_vault::SecretSummary;
use jiff::Timestamp;

use crate::error::Result;
use crate::policy::approved::Approved;
use crate::policy::{Network, build};
use crate::run::AssignedRun;
use crate::run::answer::EVENT_ASSIGNED;
use crate::run::envelope::Acquired;
use crate::run::pull::{Assigned, CheckedFleetWork, RunService, Step};

pub(in crate::run) use self::select::hosted_mcp_allowed;
use self::select::{
    build_mcp_policies, build_workspace_capabilities, collect_credential_names, mcp_secret_names,
};

struct PreparedDelivery {
    approved: Approved,
    declared: afd_credential::secrets::Declared,
    enabled_mcp: Vec<afd_connector::mcp::EnabledMcpServer>,
    notify: build::NotifyReadiness,
    capabilities: Option<af_wire::run::WorkspaceCapabilities<'static>>,
}

impl RunService {
    /// Assemble the policy and write the row that makes this runner the holder.
    pub(super) async fn deliver_with<T, F>(
        &self,
        runner_id: &Uuid7,
        checked: CheckedFleetWork,
        now: Timestamp,
        began: Instant,
        emit: &mut F,
    ) -> Result<Step<Assigned<T>>>
    where
        T: Send,
        F: for<'a> FnMut(RunPayload<'a>, AssignedRun) -> T + Send,
    {
        let network = Network {
            http_egress: checked.installed.http_egress,
            package_domains: checked.installed.package_domains,
        };
        let PreparedDelivery {
            approved,
            declared,
            enabled_mcp,
            notify,
            capabilities,
        } = self.prepare_delivery(&checked.acquired, network).await?;
        let mcp_policies = build_mcp_policies(&enabled_mcp);
        let branch = self.repair_branch_for(&checked.acquired, &approved);
        let Some(mut policy) = self
            .assemble_policy(
                runner_id,
                &checked,
                network,
                &approved,
                &declared,
                &mcp_policies,
                notify,
                branch.as_deref(),
            )
            .await?
        else {
            return Ok(Step::Stop);
        };
        if let Some(spec) = checked.acquired.subagent_spec.as_ref() {
            crate::subagent::policy::narrow_policy(&mut policy, spec);
        }
        if !self
            .refresh_durable_task_head(&checked.acquired, &approved, now)
            .await?
        {
            return Ok(Step::Stop);
        }
        self.issue_ready(
            runner_id,
            &checked,
            issue::PreparedPolicy {
                policy,
                capabilities,
            },
            now,
            began,
            emit,
        )
        .await
    }

    fn repair_branch_for(&self, acquired: &Acquired, approved: &Approved) -> Option<String> {
        if acquired.opened.head == crate::run::envelope::HeadKind::DurableTask {
            return None;
        }
        let binding = approved
            .repository_binding_with(self.broker.connectors())
            .ok()
            .flatten();
        Self::repair_branch(acquired.turn_id.as_str(), binding.as_ref())
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal assembly helper splitting policy construction out of deliver_with"
    )]
    async fn assemble_policy<'a>(
        &self,
        runner_id: &Uuid7,
        checked: &'a CheckedFleetWork,
        network: Network,
        approved: &'a Approved,
        declared: &'a afd_credential::secrets::Declared,
        mcp_servers: &'a [af_wire::policy::McpServerPolicy<'a>],
        notify: build::NotifyReadiness,
        repair_branch: Option<&'a str>,
    ) -> Result<Option<af_wire::policy::ExecutionPolicy<'a>>> {
        let durable_task =
            checked.acquired.opened.head == crate::run::envelope::HeadKind::DurableTask;
        match build::assemble(build::Inputs {
            network,
            approved,
            declared,
            provider: &checked.resolved,
            repair_branch,
            windows: self.runs.limits().tool_windows,
            judged: checked.acquired.opened.judged,
            durable_task,
            mcp_servers,
            notify,
        }) {
            Ok(policy) => Ok(Some(policy)),
            Err(misconfigured) => {
                let reason = misconfigured.detail();
                self.refused(
                    &checked.acquired,
                    label::BINDING_UNENFORCEABLE,
                    runner_id,
                    reason,
                )
                .await?;
                Ok(None)
            }
        }
    }

    async fn prepare_delivery(
        &self,
        acquired: &Acquired,
        network: Network,
    ) -> Result<PreparedDelivery> {
        let load_mcp = acquired
            .subagent_spec
            .as_ref()
            .is_none_or(|spec| spec.mcp_tools);
        let (approved, revoked, enabled_mcp, vault_entries) =
            self.read_grants_and_mcp(acquired, load_mcp).await?;
        let hosted_mcp = hosted_mcp_allowed(&enabled_mcp);
        let mcp_secret_names = mcp_secret_names(&enabled_mcp);
        let credential_names = collect_credential_names(
            &approved,
            &revoked,
            &enabled_mcp,
            &vault_entries,
            self.broker.connectors(),
        );
        let mut declared = afd_credential::secrets::declared_with_mcp(
            &self.vault,
            &acquired.workspace_id,
            &credential_names,
            &hosted_mcp,
            self.broker.connectors(),
        )
        .await?;
        declared.omit_hosts_claimed_by_connections(&mcp_secret_names);
        let approved =
            approved.with_workspace_defaults(&revoked, &declared, self.broker.connectors());
        let capabilities = build_workspace_capabilities(&declared, &enabled_mcp, network);
        let (pushover_connected, notify_configured) = self
            .notify_readiness(&acquired.workspace_id, &vault_entries)
            .await?;
        Ok(PreparedDelivery {
            approved,
            declared,
            enabled_mcp,
            notify: build::NotifyReadiness {
                pushover_connected,
                notify_configured,
            },
            capabilities,
        })
    }

    async fn refresh_durable_task_head(
        &self,
        acquired: &Acquired,
        approved: &Approved,
        now: Timestamp,
    ) -> Result<bool> {
        let (Some(durable_task_id), Some(owner)) = (
            acquired.durable_task_id.as_ref(),
            self.durable_task_reports.as_ref(),
        ) else {
            return Ok(true);
        };
        let scope = crate::durable_task::DurableTaskScope {
            fleet_id: acquired.fleet_id.clone(),
            workspace_id: acquired.workspace_id.clone(),
        };
        if owner
            .refresh_head(scope.clone(), durable_task_id.clone(), approved)
            .await?
            == crate::durable_task::HeadRefresh::Unavailable
        {
            owner
                .schedule_head_refresh_retry(scope, durable_task_id.clone(), now)
                .await?;
            return Ok(false);
        }
        Ok(true)
    }

    async fn read_grants_and_mcp(
        &self,
        acquired: &Acquired,
        load_mcp: bool,
    ) -> Result<(
        Approved,
        BTreeSet<String>,
        Vec<afd_connector::mcp::EnabledMcpServer>,
        Vec<SecretSummary>,
    )> {
        let mut connection = self.runs.pool().acquire().await?;
        let approved = Approved::read_on(&mut connection, &acquired.fleet_id).await?;
        let revoked = Approved::read_revoked_on(&mut connection, &acquired.fleet_id).await?;
        let mut enabled_mcp = if load_mcp {
            afd_connector::mcp::McpServers::list_enabled_on(&mut connection, &acquired.workspace_id)
                .await
                .map_err(crate::error::query("list enabled workspace mcp servers"))?
        } else {
            Vec::new()
        };
        drop(connection);
        if load_mcp {
            enabled_mcp.retain(|server| {
                !server
                    .secret_name
                    .as_ref()
                    .is_some_and(|name| revoked.contains(name))
            });
            if let Some(directory) = &self.runs.workspace_mcp {
                enabled_mcp = directory
                    .prepare_enabled(&acquired.workspace_id, enabled_mcp)
                    .await;
            } else {
                enabled_mcp.retain(|server| {
                    !server.secret_name.as_deref().is_some_and(|name| {
                        afd_connector::Provider::parse(name)
                            .and_then(afd_connector::Provider::mcp_resource)
                            .is_some()
                    })
                });
            }
        }
        let vault_entries = afd_vault::Directory::new(self.runs.pool().clone())
            .list(&acquired.workspace_id)
            .await?;
        Ok((approved, revoked, enabled_mcp, vault_entries))
    }

    fn repair_branch(turn_id: &str, binding: Option<&RepositoryBinding>) -> Option<String> {
        binding
            .filter(|bound| bound.access() == Access::Write)
            .map(|_write| repair::branch_for(turn_id))
    }
}

mod issue;
mod queue_wait;
mod uploads;
mod window;

fn log_issued(runner_id: &Uuid7, run_id: &Uuid7, acquired: &Acquired, issued_at: Timestamp) {
    let runner_id = runner_id.as_str();
    let run_id = run_id.as_str();
    let fleet_id = acquired.fleet_id.as_str();
    let agentsfleet_turn_id = acquired.turn_id.as_str();
    let queue_wait_ms = queue_wait::of(acquired, issued_at);
    let (event, message) = (&EVENT_ASSIGNED, format_args!("a run was issued"));
    tracing::info!(
        message,
        event,
        runner_id,
        run_id,
        fleet_id,
        agentsfleet_turn_id,
        queue_wait_ms
    );
}

#[cfg(test)]
mod tests;
