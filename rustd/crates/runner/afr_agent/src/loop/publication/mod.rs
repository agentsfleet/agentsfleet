//! Root-only publication derives its target and receipts from native task state.

mod process;

use super::Harness;
use crate::router::Lent;
use af_wire::durable_task::{DurableTaskEffectInput, DurableTaskFileChange, DurableTaskTarget};
use afr_guest_client::Spawn;
use afr_tools::{SandboxEnv, ToolErrorCode};
use guffbolt::tools::Schema;
use guffbolt::{Describe, Tool, ToolFuture, ToolOutput, ToolSpec};
use serde::Deserialize;
use std::{sync::LazyLock, time::Duration};

const NAME: &str = "propose_change";
/// The sandbox program used for both pre-validation and post-validation capture.
const CANDIDATE_SCRIPT: &str = include_str!("candidate.py");
static SCHEMA: LazyLock<Schema> = LazyLock::new(|| {
    Schema::of::<Invocation>(
        "Validate and publish the current local changes to this task's already authorized existing pull request. Supply the validation command as argv. The runner snapshots the complete candidate tree before and after validation, refuses changed/unsupported trees, and publishes with the native expected-head comparison. No merge or new PR. Wait for child agents and commands to finish first.",
    )
});

#[derive(Deserialize, schemars::JsonSchema, garde::Validate)]
#[serde(deny_unknown_fields)]
struct Invocation {
    /// Validation executable followed by its arguments, without shell interpolation.
    #[garde(length(min = 1, max = 32), inner(length(bytes, min = 1, max = 4096)))]
    validation: Vec<String>,
    /// Maximum validation runtime in seconds (bounded by runner configuration).
    #[garde(range(min = 1))]
    timeout_seconds: u32,
}

#[derive(Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Candidate {
    tested_tree: String,
    changes: Vec<DurableTaskFileChange>,
}

/// `propose_change` as a loop holds it. The root of a task that may publish
/// offers it; every other loop holds it unoffered, so a call the model makes
/// anyway reads why publication is unavailable rather than that no such tool
/// exists.
#[derive(Debug)]
pub(super) struct Propose;

/// What a loop offered `propose_change` is told: the tool is its only route to
/// the bound pull request, since the run's own push is refused.
const GUIDANCE: &str = "Changes reach the bound pull request only through `propose_change` with a validation command; `git push` is refused.";

impl Describe for Propose {
    fn guidance(&self) -> &'static str {
        GUIDANCE
    }

    fn spec(&self) -> ToolSpec<'_> {
        SCHEMA.spec(NAME)
    }
}

impl<'call, 's, 'run> Tool<Lent<'call, 's, 'run>> for Propose {
    fn call<'a>(
        &'a self,
        arguments: &'a serde_json::Value,
        cx: Lent<'call, 's, 'run>,
    ) -> ToolFuture<'a>
    where
        Lent<'call, 's, 'run>: 'a,
    {
        Box::pin(cx.harness.publish_durable_task(arguments))
    }
}

fn refused(detail: &str) -> ToolOutput {
    ToolOutput::failed(ToolErrorCode::AgentsfleetdRefused, detail)
}

// Tool output is the public boundary: retain the causal chain until this
// translation, and log only the fixed context so private candidate text stays private.
fn failed(
    code: ToolErrorCode,
    context: &'static str,
    source: impl std::error::Error + Send + Sync + 'static,
) -> ToolOutput {
    let error = crate::decision::boundary(context, source);
    tracing::debug!(event = "task_publication_refused", error_code = %error.code(), reason = %error);
    ToolOutput::failed(code, context)
}

fn invalid(
    arguments: &serde_json::Value,
    max_timeout_seconds: u32,
) -> Result<Invocation, ToolOutput> {
    let input: Invocation = serde_json::from_value(arguments.clone()).map_err(|source| {
        failed(
            ToolErrorCode::InvalidArguments,
            "Provide a bounded validation command and timeout.",
            source,
        )
    })?;
    garde::Validate::validate(&input).map_err(|source| {
        failed(
            ToolErrorCode::InvalidArguments,
            "Validation arguments exceed their bounds.",
            source,
        )
    })?;
    if input.timeout_seconds > max_timeout_seconds {
        return Err(ToolOutput::failed(
            ToolErrorCode::InvalidArguments,
            "Validation arguments exceed their bounds.",
        ));
    }
    Ok(input)
}

impl Harness<'_, '_> {
    pub(super) fn publication_allowed(&self) -> bool {
        self.publishable().is_some()
    }

    /// The task this loop may publish for, and its pull request's
    /// repository, head and tree: the root, offered a shell, of a task that
    /// may act on an existing pull request.
    fn publishable(
        &self,
    ) -> Option<(
        &af_wire::durable_task::DurableTaskContext<'static>,
        &str,
        &str,
        &str,
    )> {
        if self.depth != 0
            || !(self.selection.offers("shell") || self.selection.offers("exec_command"))
        {
            return None;
        }
        let prepared = self.task.as_ref()?;
        let task = prepared.inputs.current_durable_task.as_ref()?;
        match &task.target {
            DurableTaskTarget::ExistingPr {
                repository,
                head,
                tree,
                ..
            } => Some((task, repository.as_str(), head.as_str(), tree.as_str())),
            DurableTaskTarget::ApiOnly => None,
        }
    }

    async fn publish_durable_task(&self, arguments: &serde_json::Value) -> ToolOutput {
        match self.publication(arguments).await {
            Ok(output) | Err(output) => output,
        }
    }

    async fn publication(&self, arguments: &serde_json::Value) -> Result<ToolOutput, ToolOutput> {
        let Some((task, repository, head, tree)) = self.publishable() else {
            return Err(ToolOutput::failed(
                ToolErrorCode::NotOffered,
                "Publication is unavailable for this task.",
            ));
        };
        let input = invalid(
            arguments,
            self.shared
                .limits
                .publication
                .max_validation_timeout_seconds,
        )?;
        if self
            .shared
            .registry
            .list()
            .iter()
            .any(|child| child.status == guffbolt::agents::Kind::Running)
        {
            return Err(refused(
                "Wait for child agents to finish before validating and publishing.",
            ));
        }
        let agent = self
            .shared
            .agent
            .peek()
            .ok_or_else(|| refused("Publication requires the task workspace."))?;
        // No background session may keep editing while this root validates.
        if self
            .shared
            .run
            .sessions
            .close_all(&SandboxEnv::new(agent))
            .await
            > 0
        {
            return Err(refused(
                "Open commands were stopped. Review their output, then request validation again.",
            ));
        }
        let effects = self
            .shared
            .run
            .verbs
            .durable_task_effects(af_wire::durable_task::DurableTaskEffectsQuery {
                fencing_token: self.shared.fencing_token,
                durable_task_id: task.durable_task_id.to_string(),
                ordinal_after: self.reconciled_effect_ordinal,
                starting_after: None,
                limit: 1,
            })
            .await
            .map_err(|source| {
                failed(
                    ToolErrorCode::AgentsfleetdRefused,
                    "Publication receipts could not be reconciled.",
                    crate::decision::native(source),
                )
            })?;
        if !effects.effects.is_empty() {
            return Err(refused(
                "A previous publication must be reconciled at the next completed action boundary before another attempt.",
            ));
        }
        let name = repository
            .split_once('/')
            .map(|(_, name)| name)
            .ok_or_else(|| refused("Native repository identity is invalid."))?;
        let (before, output) = self.validated_candidate(agent, name, tree, &input).await?;
        let effect = self.submit_candidate(task, head, before).await?;
        let confirmed = effect.state == af_wire::durable_task::DurableTaskEffectState::Confirmed
            && effect.commit.is_some();
        let output = serde_json::json!({ "publication": effect,
            "validation": { "argv": input.validation, "exit_code": 0, "output": String::from_utf8_lossy(&output) } }).to_string();
        Ok(if confirmed {
            ToolOutput::succeeded(output)
        } else {
            refused(&output)
        })
    }

    async fn submit_candidate(
        &self,
        task: &af_wire::durable_task::DurableTaskContext<'_>,
        head: &str,
        before: Candidate,
    ) -> Result<af_wire::durable_task::DurableTaskEffect, ToolOutput> {
        let request = DurableTaskEffectInput {
            operation_id: crate::decision::identity().map_err(|source| {
                failed(
                    ToolErrorCode::AgentsfleetdRefused,
                    "Publication identity is unavailable.",
                    source,
                )
            })?,
            fencing_token: self.shared.fencing_token,
            durable_task: af_wire::durable_task::DecisionDurableTaskVersion {
                durable_task_id: task.durable_task_id.to_string(),
                generation: task.generation,
            },
            source_item_id: task.originating_item_id.to_string(),
            covered_input_sequence: self.incorporated_input_sequence,
            expected_head: head.to_owned(),
            tested_tree: before.tested_tree,
            changes: before.changes,
        };
        garde::Validate::validate(&request).map_err(|source| {
            failed(
                ToolErrorCode::AgentsfleetdRefused,
                "The candidate exceeds supported publication paths or content bounds.",
                source,
            )
        })?;
        let effect = self.shared.run.verbs.durable_task_publish(request).await
            .map_err(|source| failed(ToolErrorCode::AgentsfleetdRefused, "Publication did not return a confirmed outcome. Reconcile its native receipt before another attempt.", crate::decision::native(source)))?;
        Ok(effect)
    }

    async fn validated_candidate(
        &self,
        agent: &dyn afr_guest_client::GuestAgent,
        name: &str,
        tree: &str,
        input: &Invocation,
    ) -> Result<(Candidate, Vec<u8>), ToolOutput> {
        let before = self.candidate(agent, name, tree).await?;
        if before.changes.is_empty() {
            return Err(refused("There are no local changes to publish."));
        }
        let (program, args) = input
            .validation
            .split_first()
            .ok_or_else(|| refused("Validation command is empty."))?;
        let validation = Spawn::program(program)
            .args(args)
            .cwd(name)
            .env("NO_COLOR", "1")
            .env("TERM", "dumb")
            .env("LANG", "C.UTF-8");
        let output = process::run(
            agent,
            validation,
            Duration::from_secs(u64::from(input.timeout_seconds)),
            &self.stop,
            self.shared.limits.publication.validation_output_max_bytes,
            false,
        )
        .await?;
        let after = self.candidate(agent, name, tree).await?;
        if before != after {
            return Err(refused(
                "Validation changed the candidate tree. Review those changes and validate again before publication.",
            ));
        }
        Ok((before, output))
    }

    async fn candidate(
        &self,
        agent: &dyn afr_guest_client::GuestAgent,
        repository: &str,
        tree: &str,
    ) -> Result<Candidate, ToolOutput> {
        let spawn = Spawn::program("python3")
            .args(["-I", "-S", "-c", CANDIDATE_SCRIPT, tree])
            .cwd(repository);
        let bytes = process::run(
            agent,
            spawn,
            self.shared.limits.publication.candidate_snapshot_timeout,
            &self.stop,
            2 * 1024 * 1024,
            true,
        )
        .await?;
        serde_json::from_slice(&bytes).map_err(|source| {
            failed(
                ToolErrorCode::AgentsfleetdRefused,
                "The sandbox did not return a complete supported candidate tree.",
                source,
            )
        })
    }
}

#[cfg(test)]
mod tests;
