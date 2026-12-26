//! Root-only publication derives its target and receipts from native task state.

mod candidate;
mod refusal;
mod validation;

use super::Harness;
use crate::router::Lent;
use af_core::error_code;
use af_core::problem::Problem;
use af_wire::durable_task::{DurableTaskEffectInput, DurableTaskTarget};
use af_wire::protocol::MESSAGE_BYTES_MAX;
use af_wire::tool_trace::encoded_len;
use afr_tools::verbs::Unanswered;
use afr_tools::{SandboxEnv, ToolErrorCode};
use guffbolt::tools::Schema;
use guffbolt::{Describe, Tool, ToolFuture, ToolOutput, ToolSpec};
use serde::Deserialize;
use std::sync::LazyLock;

use self::candidate::{Candidate, candidate};
use self::refusal::Refusal;

pub(super) const NAME: &str = "propose_change";
static SCHEMA: LazyLock<Schema> = LazyLock::new(|| {
    Schema::of::<Invocation>(
        "Validate and publish the current local changes to this task's already authorized existing pull request. Supply the validation command as argv. The runner snapshots the complete candidate tree before and after validation, refuses changed/unsupported trees, and publishes with the native expected-head comparison. No merge or new PR. Wait for child agents and commands to finish first.",
    )
});

#[derive(Deserialize, schemars::JsonSchema, garde::Validate)]
#[serde(deny_unknown_fields)]
struct Invocation {
    /// Validation executable followed by its arguments, without shell interpolation.
    #[garde(length(min = 1), inner(length(min = 1)))]
    validation: Vec<String>,
    /// Longest validation may run, in seconds. Omit for all the working time this run has left.
    #[garde(inner(range(min = 1)))]
    timeout_seconds: Option<u32>,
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

/// What a call whose command or time cannot be run reads.
const INVALID_COMMAND: &str =
    "`validation` needs a program and no empty argument, and `timeout_seconds` must be at least 1.";

/// What a call made after the run's working time reads.
const NO_TIME_LEFT: &str = "This run's working time is over, so validation did not start and nothing was published. Ask for the publication at the start of the task's next run.";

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

/// The sandbox did not do what was asked of it.
fn unavailable(source: af_guest_wire::Error) -> ToolOutput {
    failed(
        ToolErrorCode::SandboxUnavailable,
        "The task's workspace did not answer, so nothing was published.",
        source,
    )
}

/// The run was stopped while a command ran.
fn interrupted() -> ToolOutput {
    ToolOutput::failed(
        ToolErrorCode::Interrupted,
        "The run was stopped before its change was read and validated, so nothing was published.",
    )
}

/// Records that a command could not be ended, so it may still run in the
/// workspace.
fn left_running(error_code: &'static str, reason: &str) {
    let event = "publication_command_kill_failed";
    tracing::warn!(event, error_code, ?reason);
}

/// A command's ending never arrived.
fn lost() -> ToolOutput {
    ToolOutput::failed(
        ToolErrorCode::Interrupted,
        "The task's workspace went away before its change was read and validated, so nothing was published.",
    )
}

/// What the daemon's refusal of a publication says: only one whose result
/// nobody knows yet has to be reconciled first.
fn unpublished(reason: Unanswered) -> ToolOutput {
    let known = match reason {
        Unanswered::Refused(Some(code)) => {
            code != error_code::DURABLE_TASK_EFFECT_UNCERTAIN && Problem::of(code).status() < 500
        }
        Unanswered::Refused(None) | Unanswered::Unreachable => false,
    };
    let detail = reason.detail();
    if known {
        return refused(&detail);
    }
    refused(&format!(
        "The publication has no confirmed result, so it must be reconciled before another attempt. {detail}"
    ))
}

fn invalid(arguments: &serde_json::Value) -> Result<Invocation, ToolOutput> {
    let input: Invocation = serde_json::from_value(arguments.clone()).map_err(|source| {
        failed(
            ToolErrorCode::InvalidArguments,
            "Provide `validation` as a list of texts, and `timeout_seconds` as a whole number or not at all.",
            source,
        )
    })?;
    garde::Validate::validate(&input)
        .map_err(|source| failed(ToolErrorCode::InvalidArguments, INVALID_COMMAND, source))?;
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
        if self.depth != 0 || !self.selection.offers("run_command") {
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
        let input = invalid(arguments)?;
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
        if let Some(refusal) = &effect.refusal {
            return Err(refused(refusal));
        }
        let confirmed = effect.state == af_wire::durable_task::DurableTaskEffectState::Confirmed
            && effect.commit.is_some();
        let output = serde_json::json!({ "publication": effect,
            "validation": { "argv": input.validation, "exit_code": 0, "output": output } })
        .to_string();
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
        // The files fit; their names, and the quotes around them, may not.
        let bytes = encoded_len(&request);
        if bytes > MESSAGE_BYTES_MAX {
            let largest = None;
            return Err(Refusal::TooLarge { bytes, largest }.into());
        }
        self.shared
            .run
            .verbs
            .durable_task_publish(request)
            .await
            .map_err(unpublished)
    }

    /// The change as it stands both before and after the command that validates
    /// it, and what that command printed.
    async fn validated_candidate(
        &self,
        agent: &dyn afr_guest_client::GuestAgent,
        name: &str,
        tree: &str,
        input: &Invocation,
    ) -> Result<(Candidate, String), ToolOutput> {
        let before = candidate(agent, name, tree, &self.stop).await?;
        if before.changes.is_empty() {
            return Err(refused("There are no local changes to publish."));
        }
        let left = self
            .durable_task_working_time()
            .ok_or_else(|| refused(NO_TIME_LEFT))?;
        let output = validation::validate(agent, name, input, left, &self.stop).await?;
        let after = candidate(agent, name, tree, &self.stop).await?;
        if before != after {
            return Err(refused(
                "Validation changed the files it was checking, so nothing was published. Review those changes and ask again.",
            ));
        }
        Ok((before, output))
    }
}
