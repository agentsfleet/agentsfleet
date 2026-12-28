//! The delivery half: what an assignment that passes its start check becomes.

mod metadata;
mod select;

use std::time::Instant;

use af_core::id::Uuid7;
use af_core::repair;
use af_core::turn::label;
use af_fleet_runtime::config::{Access, RepositoryBinding};
use af_wire::run::RunPayload;
use afd_app::Provider;
use jiff::Timestamp;

use crate::durable_task::HeadRefresh;
use crate::error::Result;
use crate::policy::{Network, build};
use crate::run::AssignedRun;
use crate::run::answer::EVENT_ASSIGNED;
use crate::run::envelope::Acquired;
use crate::run::pull::{Assigned, CheckedFleetWork, RunService, Step};

use self::metadata::DeliveryMetadata;
pub(in crate::run) use self::metadata::{ScrubberMetadata, read_scrubber_on};
pub(in crate::run) use self::select::hosted_mcp_allowed;
use self::select::{
    build_mcp_policies, build_workspace_capabilities, collect_tenant_secret_names,
    collect_workspace_secret_names,
};

struct PreparedDelivery {
    declared: afd_credential::secrets::Declared,
    repository_binding: Option<RepositoryBinding>,
    enabled_mcp: Vec<afd_app::mcp::EnabledMcpServer>,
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
        let (effort, fallback) = checked.effort();
        let network = Network {
            http_egress: checked.installed.http_egress,
            package_domains: checked.installed.package_domains,
        };
        let PreparedDelivery {
            declared,
            repository_binding,
            enabled_mcp,
            notify,
            capabilities,
        } = self.prepare_delivery(&checked.acquired, network).await?;
        let mcp_policies = build_mcp_policies(&enabled_mcp);
        let branch = Self::repair_branch_for(&checked.acquired, repository_binding.as_ref());
        let Some(mut policy) = self
            .assemble_policy(
                runner_id,
                &checked,
                network,
                &declared,
                repository_binding.as_ref(),
                &mcp_policies,
                notify,
                branch.as_deref(),
            )
            .await?
        else {
            return Ok(Step::Stop);
        };
        policy.reasoning_effort = effort;
        policy.effort_fallback = fallback;
        if let Some(spec) = checked.acquired.subagent_spec.as_ref() {
            crate::subagent::policy::narrow_policy(&mut policy, spec);
        }
        if !self
            .refresh_durable_task_head(&checked.acquired, now)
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

    fn repair_branch_for(
        acquired: &Acquired,
        binding: Option<&RepositoryBinding>,
    ) -> Option<String> {
        if acquired.opened.head == crate::run::envelope::HeadKind::DurableTask {
            return None;
        }
        Self::repair_branch(acquired.turn_id.as_str(), binding)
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
        declared: &'a afd_credential::secrets::Declared,
        repository_binding: Option<&'a RepositoryBinding>,
        mcp_servers: &'a [af_wire::policy::McpServerPolicy<'a>],
        notify: build::NotifyReadiness,
        repair_branch: Option<&'a str>,
    ) -> Result<Option<af_wire::policy::ExecutionPolicy<'a>>> {
        let durable_task =
            checked.acquired.opened.head == crate::run::envelope::HeadKind::DurableTask;
        match build::assemble(build::Inputs {
            network,
            declared,
            repository_binding,
            provider: &checked.resolved,
            repair_branch,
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
        let DeliveryMetadata {
            restrictions,
            checkout_repos,
            enabled_mcp,
            vault_entries,
            org_connections,
        } = self.read_access_and_mcp(acquired).await?;
        let hosted_mcp = hosted_mcp_allowed(&enabled_mcp);
        let workspace_names = collect_workspace_secret_names(&restrictions, &vault_entries);
        let tenant_names = collect_tenant_secret_names(
            &restrictions,
            &enabled_mcp,
            &hosted_mcp,
            &org_connections,
            self.broker.apps(),
        );
        let declared = afd_credential::secrets::declared_workspace_defaults(
            &self.vault,
            &acquired.opened.tenant_id,
            &acquired.workspace_id,
            &workspace_names,
            &tenant_names,
            &hosted_mcp,
            self.broker.apps(),
        )
        .await?;
        let available_providers: std::collections::BTreeMap<&str, Option<&str>> = declared
            .mintable()
            .iter()
            .map(|entry| (entry.app.as_ref(), entry.git_origin.as_deref()))
            .collect();
        let read_only = acquired.durable_task_id.is_some()
            || acquired
                .subagent_spec
                .as_ref()
                .is_some_and(|spec| spec.read_only);
        let access = if read_only {
            Access::Read
        } else {
            Access::Write
        };
        let repository_binding = checkout_repos.binding(&available_providers, access);
        let capabilities = build_workspace_capabilities(&declared, &enabled_mcp, network);
        let (pushover_connected, notify_configured) =
            if restrictions.is_vault_restricted(Provider::Pushover.grant_key()) {
                (false, false)
            } else {
                self.notify_readiness(&acquired.opened.tenant_id, &org_connections)
                    .await?
            };
        Ok(PreparedDelivery {
            declared,
            repository_binding,
            enabled_mcp,
            notify: build::NotifyReadiness {
                pushover_connected,
                notify_configured,
            },
            capabilities,
        })
    }

    async fn refresh_durable_task_head(&self, acquired: &Acquired, now: Timestamp) -> Result<bool> {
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
        match owner
            .refresh_head(scope.clone(), durable_task_id.clone())
            .await?
        {
            HeadRefresh::Proceed => Ok(true),
            HeadRefresh::Blocked => Ok(false),
            HeadRefresh::Unavailable => {
                owner
                    .schedule_head_refresh_retry(scope, durable_task_id.clone(), now)
                    .await?;
                Ok(false)
            }
        }
    }

    async fn read_access_and_mcp(&self, acquired: &Acquired) -> Result<DeliveryMetadata> {
        let same_vault_pool = self.vault.uses_pool(self.runs.pool());
        let mut metadata = {
            let mut connection = self.runs.pool().acquire().await?;
            metadata::read_on(
                &mut connection,
                &acquired.fleet_id,
                &acquired.opened.tenant_id,
                &acquired.workspace_id,
                same_vault_pool,
            )
            .await?
        };
        select::filter_enabled_mcp(
            &mut metadata.enabled_mcp,
            &metadata.restrictions,
            self.runs.workspace_mcp.is_some(),
        );
        if let Some(directory) = &self.runs.workspace_mcp {
            metadata.enabled_mcp = directory
                .prepare_enabled(&acquired.opened.tenant_id, metadata.enabled_mcp)
                .await;
        }
        if !same_vault_pool {
            metadata.org_connections = self
                .vault
                .tenant_list_names_by_kind(&acquired.opened.tenant_id, afd_vault::Kind::Connection)
                .await?;
        }
        Ok(metadata)
    }

    fn repair_branch(turn_id: &str, binding: Option<&RepositoryBinding>) -> Option<String> {
        binding
            .filter(|bound| bound.access() == Access::Write)
            .map(|_write| repair::branch_for(turn_id))
    }
}

mod best_effort;
mod best_effort_fallback;
mod compaction;
mod conn;
mod context;
mod issue;
mod queue_wait;
mod uploads;
mod window;

pub(in crate::run) use self::conn::ContextConn;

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
