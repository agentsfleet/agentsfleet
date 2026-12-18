//! The delivery half: what an assignment that passes its start check becomes.
//!
//! Split from [`super::pull`] at the seam the verb itself has. Everything up
//! to the start check is a sequence of REFUSALS — money, gates, spellings — and
//! everything after it is a construction. The two halves fail differently
//! enough that reading them together obscures both: a refusal writes a
//! terminal row and answers no-work, while a construction failure here means
//! the fleet's own configuration cannot be enforced.

use std::time::Instant;

use af_core::id::Uuid7;
use af_fleet_runtime::config::{Access, RepositoryBinding};
use jiff::Timestamp;

use crate::error::Result;
use crate::policy::approved::Approved;
use crate::policy::{Network, build};
use crate::run::AssignedRun;
use crate::run::answer::EVENT_ASSIGNED;
use crate::run::envelope::Acquired;
use crate::run::pull::{Assigned, CheckedFleetWork, RunService, Step};
use af_core::repair;
use af_core::turn::label;
use af_wire::run::RunPayload;

impl RunService {
    /// Assemble the policy and write the row that makes this runner the holder.
    ///
    /// Named `deliver` rather than `issue`: `Runs::issue` writes the ROW, and
    /// this is the whole delivery around it. Answers [`Step::Go`] only when
    /// that row was written.
    ///
    /// The policy is read from the fleet row and the grants a person approved
    /// for it, fresh for every run: a revoke reaches the next run.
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
        let (approved, revoked, enabled_mcp, workspace_vault) =
            self.read_grants_and_mcp(&checked.acquired).await?;
        let mcp_policies = build_mcp_policies(&enabled_mcp);
        let credential_names =
            collect_credential_names(&approved, &revoked, &enabled_mcp, &workspace_vault);
        let mut declared = afd_credential::secrets::declared(
            &self.vault,
            &checked.acquired.workspace_id,
            &credential_names,
            self.broker.connectors(),
        )
        .await?;
        for name in enabled_mcp
            .iter()
            .filter_map(|server| server.secret_name.as_deref())
            .filter(|name| hosted_grant(name))
        {
            declared.keep_access_token(name);
        }
        let approved = approved.with_workspace_defaults(&revoked, &declared);
        let capabilities = build_workspace_capabilities(&declared, &enabled_mcp);
        // An unreadable approved scope ends the event in the assembly below.
        let binding = approved.repository_binding().ok().flatten();
        let durable_task =
            checked.acquired.opened.head == crate::run::envelope::HeadKind::DurableTask;
        let branch = if durable_task {
            None
        } else {
            Self::repair_branch(checked.acquired.turn_id.as_str(), binding.as_ref())
        };
        let mut policy = match build::assemble(build::Inputs {
            network: Network {
                http_egress: checked.installed.http_egress,
                package_domains: checked.installed.package_domains,
            },
            approved: &approved,
            declared: &declared,
            provider: &checked.resolved,
            repair_branch: branch.as_deref(),
            windows: self.runs.limits().tool_windows,
            judged: checked.acquired.opened.judged,
            durable_task,
            mcp_servers: &mcp_policies,
        }) {
            Ok(policy) => policy,
            // Assembly reads nothing and refuses only an approved scope it
            // cannot enforce, so nothing about the next poll will be
            // different and the event ends. Its detail is stored, never the
            // `[CODE]` rendering.
            Err(misconfigured) => {
                let reason = misconfigured.detail();
                return self
                    .refused(
                        &checked.acquired,
                        label::BINDING_UNENFORCEABLE,
                        runner_id,
                        reason,
                    )
                    .await
                    .map(|()| Step::Stop);
            }
        };
        if let Some(spec) = checked.acquired.subagent_spec.as_ref() {
            crate::subagent::policy::narrow_policy(&mut policy, spec);
        }
        if let (Some(durable_task_id), Some(owner)) = (
            checked.acquired.durable_task_id.as_ref(),
            self.durable_task_reports.as_ref(),
        ) {
            let scope = crate::durable_task::DurableTaskScope {
                fleet_id: checked.acquired.fleet_id.clone(),
                workspace_id: checked.acquired.workspace_id.clone(),
            };
            if owner
                .refresh_head(scope.clone(), durable_task_id.clone(), &approved)
                .await?
                == crate::durable_task::HeadRefresh::Unavailable
            {
                owner
                    .schedule_head_refresh_retry(scope, durable_task_id.clone(), now)
                    .await?;
                return Ok(Step::Stop);
            }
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

    async fn read_grants_and_mcp(
        &self,
        acquired: &Acquired,
    ) -> Result<(
        Approved,
        std::collections::BTreeSet<String>,
        Vec<afd_connector::mcp::EnabledMcpServer>,
        Vec<String>,
    )> {
        let mut connection = self.runs.pool().acquire().await?;
        let approved = Approved::read_on(&mut connection, &acquired.fleet_id).await?;
        let revoked = Approved::read_revoked_on(&mut connection, &acquired.fleet_id).await?;
        let mut enabled_mcp = afd_connector::mcp::McpServers::list_enabled_on(
            &mut connection,
            &acquired.workspace_id,
        )
        .await
        .map_err(crate::error::query("list enabled workspace mcp servers"))?;
        drop(connection);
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
            enabled_mcp.retain(|server| !server.secret_name.as_deref().is_some_and(hosted_grant));
        }
        let vault_entries = afd_vault::Directory::new(self.runs.pool().clone())
            .list(&acquired.workspace_id)
            .await?;
        let workspace_vault = vault_entries
            .into_iter()
            .filter(|entry| {
                entry.kind() == afd_vault::Kind::CustomSecret
                    && entry.name != afd_vault::CHECKPOINT_KEY_NAME
            })
            .map(|entry| entry.name)
            .collect();
        Ok((approved, revoked, enabled_mcp, workspace_vault))
    }

    /// The branch a write-bound run may author on.
    ///
    /// `None` for no binding or a read binding. The caller skips it for a
    /// durable task run, which publishes through the daemon rather than
    /// opening a draft pull request.
    ///
    /// # The branch names the EVENT, and the grant is what authorises it
    ///
    /// `uq_integration_grants_fleet_kind_service` makes the GitHub grant one row
    /// for the fleet's whole life, so a branch named for the grant would have
    /// every event author on one branch, and a second run would force-update
    /// the first run's head. Authority is the approved grant, read at the
    /// mint, which is the only path to a token. Identity is the event, which
    /// is unique per run — and that is all the branch has to carry, because
    /// `RepositoryBinding.repair_branch` hands that exact name to the run's
    /// prompt. No fleet and no workspace in the name: an identifier read
    /// off a public repository says when, never whose.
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

/// The `runner_run_issued` line, with how long the event waited for a runner.
fn log_issued(runner_id: &Uuid7, run_id: &Uuid7, acquired: &Acquired, issued_at: Timestamp) {
    // Hoisted: the `log` bridge duplicates field expressions and llvm-cov
    // scores the dead copy.
    let runner_id = runner_id.as_str();
    let run_id = run_id.as_str();
    let fleet_id = acquired.fleet_id.as_str();
    let agentsfleet_turn_id = acquired.turn_id.as_str();
    let queue_wait_ms = queue_wait::of(acquired, issued_at);
    {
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
    };
}

fn build_mcp_policies(
    enabled_mcp: &[afd_connector::mcp::EnabledMcpServer],
) -> Vec<af_wire::policy::McpServerPolicy<'_>> {
    enabled_mcp
        .iter()
        .map(|server| af_wire::policy::McpServerPolicy {
            slug: std::borrow::Cow::Borrowed(&server.slug),
            endpoint_url: std::borrow::Cow::Borrowed(&server.endpoint_url),
            auth_kind: std::borrow::Cow::Borrowed(server.auth_kind.as_str()),
            secret_name: server
                .secret_name
                .as_deref()
                .map(std::borrow::Cow::Borrowed),
            auth_header: server
                .auth_header
                .as_deref()
                .map(std::borrow::Cow::Borrowed),
        })
        .collect()
}

fn hosted_grant(name: &str) -> bool {
    afd_connector::Provider::parse(name)
        .and_then(afd_connector::Provider::mcp_resource)
        .is_some()
}

fn reserved_for_platform(name: &str) -> bool {
    hosted_grant(name)
        || name == afd_vault::CHECKPOINT_KEY_NAME
        || afd_connector::Provider::from_app_key(name).is_some()
}

fn collect_credential_names<'a>(
    approved: &'a Approved,
    revoked: &std::collections::BTreeSet<String>,
    enabled_mcp: &'a [afd_connector::mcp::EnabledMcpServer],
    workspace_vault: &'a [String],
) -> Vec<&'a str> {
    let mut names = approved.names();
    names.retain(|name| !reserved_for_platform(name));
    for secret in workspace_vault {
        if !reserved_for_platform(secret)
            && !revoked.contains(secret)
            && !names.contains(&secret.as_str())
        {
            names.push(secret.as_str());
        }
    }
    for server in enabled_mcp {
        if let Some(secret) = server.secret_name.as_deref()
            && !names.contains(&secret)
        {
            names.push(secret);
        }
    }
    names
}

fn build_workspace_capabilities(
    declared: &afd_credential::secrets::Declared,
    enabled_mcp: &[afd_connector::mcp::EnabledMcpServer],
) -> Option<af_wire::run::WorkspaceCapabilities<'static>> {
    use std::borrow::Cow;

    let connected_integrations: Vec<Cow<'static, str>> = declared
        .mintable()
        .iter()
        .map(|entry| Cow::Owned(entry.name.as_ref().to_owned()))
        .collect();
    let mcp_servers: Vec<af_wire::run::McpCapability<'static>> = enabled_mcp
        .iter()
        .map(|server| af_wire::run::McpCapability {
            slug: Cow::Owned(server.slug.clone()),
            display_name: Cow::Owned(server.display_name.clone()),
        })
        .collect();
    let secret_names: Vec<Cow<'static, str>> = declared
        .secrets_map()
        .keys()
        .map(|name| Cow::Owned(name.clone()))
        .collect();
    let capabilities = af_wire::run::WorkspaceCapabilities {
        connected_integrations,
        mcp_servers,
        secret_names,
    };
    (!capabilities.is_empty()).then_some(capabilities)
}

#[cfg(test)]
mod tests;
