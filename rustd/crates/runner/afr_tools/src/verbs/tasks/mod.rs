//! `task_start`, `task_input`, and `task_control`: the fleet's own model starts
//! tasks, writes what a task reads, and pauses, resumes, or cancels its tasks.
//!
//! ```text
//!  task_start {title, objective, target, statements}
//!     ─► one new-work item ─┐
//!  task_input {durable_task_id, text}
//!     ─► one steer item ────┴─► POST L/durable_tasks/bindings {source_turn_id, operation_id, items: [it]}
//!  task_control {durable_task_id, action}
//!     ─► POST L/durable_tasks/{durable_task_id}/control {fencing_token, action}
//! ```
//!
//! Each binding call derives its own per-call `UUIDv7` `operation_id` from the
//! source turn and call identity, so one message may bind several tasks while a
//! retry of the same call replays cleanly.

use af_wire::decision::NoulCriteria;
use af_wire::durable_task::{
    DurableTaskBindingItem, DurableTaskBindingsInput, DurableTaskBindingsResponse,
    DurableTaskControlAction, DurableTaskInputAction, DurableTaskRequestedTarget,
    DurableTaskStatement,
};
use garde::Validate as _;
use guffbolt::ToolOutput;
use schemars::JsonSchema;
use serde::Deserialize;

use super::answered_with;
use crate::catalog::{Entry, TASK_CONTROL, TASK_INPUT, TASK_START};
use crate::handler::Handler;
use crate::runtime::{ToolContext, ToolErrorCode};

/// What a task works on.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
enum Target {
    /// Work through the HTTP tools, with no repository checked out.
    ApiOnly,
    /// Work on one open pull request the person named.
    ExistingPr {
        /// The repository, as `owner/name`.
        repository: String,
        /// The pull request's number.
        number: u32,
    },
}

/// One yes-or-no statement the task is judged done against.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
struct Statement {
    /// A stable key, such as `checks-green`: letters, digits, `_`, `.` and
    /// `-`, unique within the task.
    id: String,
    /// The question, such as "Do PR 88's required checks pass on its head?".
    question: String,
    /// What evidence means yes.
    yes: String,
    /// What evidence means no.
    no: String,
}

/// `task_start`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewTask {
    /// A short name a person reads in the fleet's task list.
    title: String,
    /// The task's written objective, self-contained for the task's runs.
    objective: String,
    /// The admitted message or report turn the task comes from. Defaults to the newest turn.
    source_turn_id: Option<String>,
    /// What the task works on.
    target: Target,
    /// What must hold for the task to be done: at least one.
    statements: Vec<Statement>,
}

/// `task_input`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Steering {
    /// The unfinished task, as the prompt lists it.
    durable_task_id: String,
    /// The exact guidance written for that task to read on its next step.
    text: String,
}

/// Lifecycle control action for `task_control`.
#[derive(Debug, Clone, Copy, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
enum ControlAction {
    /// Pause admitted work without discarding progress.
    Pause,
    /// Resume paused or blocked work without resetting allowances.
    Resume,
    /// Cancel the task and stop further execution.
    Cancel,
}

/// `task_control`'s arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct Control {
    /// The task to pause, resume, or cancel, as listed in the prompt.
    durable_task_id: String,
    /// The lifecycle move: `pause`, `resume`, or `cancel`.
    action: ControlAction,
}

/// Starts a durable task with an objective written by the fleet's model.
#[derive(Debug)]
pub(crate) struct TaskStart;

#[async_trait::async_trait]
impl Handler for TaskStart {
    // Only the daemon's publisher advances an existing pull request's branch
    // on a durable task run.
    const GUIDANCE: &'static str = "Use task_start when the newest message or task report asks for work that must continue beyond this run, such as any change to an existing pull request, which only a task can publish. Durable tasks run in isolated sandboxes; files written inside a task do not appear in this chat workspace unless shared externally (for example, pushed to a repository).";
    const ENTRY: &'static Entry = &TASK_START;
    const DESCRIPTION: &'static str = "Call this tool only when the newest message or task report \
        asks for work that must keep going past this run, such as fixing something until a \
        check passes. A change to an existing pull request is always such work: only a task \
        publishes to its branch, and this run cannot push there. Do not call it for a question, \
        a greeting or an approval; answer those in plain text. Starts a task with the objective \
        you write, judged done against the statements you write; its first run follows this one.";
    type Arguments = NewTask;

    async fn run(&self, arguments: NewTask, context: ToolContext<'_, '_>) -> ToolOutput {
        let source_turn_id = match source_turn(&context, arguments.source_turn_id).await {
            Ok(turn_id) => turn_id,
            Err(refusal) => return refusal,
        };
        let mask = &context.run.text_mask;
        let item = DurableTaskBindingItem::NewWork {
            title: mask.mask_owned(arguments.title),
            objective: mask.mask_owned(arguments.objective),
            target: match arguments.target {
                Target::ApiOnly => DurableTaskRequestedTarget::ApiOnly,
                Target::ExistingPr { repository, number } => {
                    DurableTaskRequestedTarget::ExistingPr { repository, number }
                }
            },
            statements: arguments
                .statements
                .into_iter()
                .map(|entry| statement(entry, mask))
                .collect(),
        };
        bind(context, source_turn_id, item).await
    }
}

/// Hands fleet-written text to an unfinished task.
#[derive(Debug)]
pub(crate) struct TaskInput;

#[async_trait::async_trait]
impl Handler for TaskInput {
    const GUIDANCE: &'static str = "Use task_input when the newest message or task report asks for work on, or answers, one of the unfinished tasks listed under Durable tasks; write only the instructions that task needs, and do not do that work in this run.";
    const ENTRY: &'static Entry = &TASK_INPUT;
    const DESCRIPTION: &'static str = "Call this tool only when the newest message or task report \
        steers one of the fleet's unfinished tasks the prompt lists: it asks for work on that \
        task's goal or answers why the task stopped. Do not call it for a question, a greeting \
        or an approval; answer those in plain text. Hands the `text` you write to that task, \
        which wakes if it is waiting or blocked and reads only that text.";
    type Arguments = Steering;

    async fn run(&self, arguments: Steering, context: ToolContext<'_, '_>) -> ToolOutput {
        let source_turn_id = match source_turn(&context, None).await {
            Ok(turn_id) => turn_id,
            Err(refusal) => return refusal,
        };
        let item = DurableTaskBindingItem::Steer {
            durable_task_id: arguments.durable_task_id,
            text: context.run.text_mask.mask_owned(arguments.text),
        };
        bind(context, source_turn_id, item).await
    }
}

/// Pauses, resumes, or cancels one of the fleet's tasks.
#[derive(Debug)]
pub(crate) struct TaskControl;

#[async_trait::async_trait]
impl Handler for TaskControl {
    const GUIDANCE: &'static str = "Use task_control to pause, resume, or cancel one of the fleet's tasks listed under Durable tasks. On a bare stop request, pause the task or tasks the stop is about. Never call task_control for a read-only status or progress question.";
    const ENTRY: &'static Entry = &TASK_CONTROL;
    const DESCRIPTION: &'static str = "Pause, resume, or cancel one of this fleet's durable tasks \
        under the current run's authority. Use `pause` to halt a running or waiting task without \
        discarding its progress, `resume` to continue a paused or blocked task, or `cancel` to \
        stop it permanently.";
    type Arguments = Control;

    async fn run(&self, arguments: Control, context: ToolContext<'_, '_>) -> ToolOutput {
        if af_core::id::Uuid7::parse(&arguments.durable_task_id).is_err() {
            return ToolOutput::failed(
                ToolErrorCode::InvalidArguments,
                "durable_task_id must be a UUIDv7.",
            );
        }
        let action = match arguments.action {
            ControlAction::Pause => DurableTaskControlAction::Pause,
            ControlAction::Resume => DurableTaskControlAction::Resume,
            ControlAction::Cancel => DurableTaskControlAction::Cancel,
        };
        answered_with(
            context
                .run
                .verbs
                .durable_task_control(&arguments.durable_task_id, action)
                .await,
            |response| {
                ToolOutput::succeeded(format!(
                    "Task {} is now {} (generation {}).",
                    response.durable_task_id,
                    response.state.as_str(),
                    response.generation
                ))
            },
        )
    }
}

async fn source_turn(
    context: &ToolContext<'_, '_>,
    turn_id: Option<String>,
) -> Result<String, ToolOutput> {
    if let Some(turn_id) = turn_id {
        return Ok(turn_id);
    }
    let latest = context.run.task_source.lock().await;
    latest
        .as_ref()
        .map(|message| message.turn_id.clone())
        .ok_or_else(|| {
            ToolOutput::failed(
                ToolErrorCode::InvalidArguments,
                "No eligible source message or task report turn is available for this run. \
                 Durable task steering requires a human user message or task report turn \
                 (machine/API-key steer turns cannot start or steer tasks).",
            )
        })
}

fn statement(statement: Statement, mask: &af_egress::TextMask) -> DurableTaskStatement {
    DurableTaskStatement {
        id: statement.id,
        question: mask.mask_owned(statement.question),
        criteria: NoulCriteria {
            yes: mask.mask_owned(statement.yes),
            no: mask.mask_owned(statement.no),
        },
    }
}

/// Derives a deterministic RFC 9562 `UUIDv7` `operation_id` for one tool call.
fn call_operation_id(source_turn_id: &str, call_id: &str, call_number: u64) -> String {
    let hash =
        af_core::etag::sha256_hex(format!("{source_turn_id}:{call_id}:{call_number}").as_bytes());
    let valid_turn = af_core::id::Uuid7::parse(source_turn_id).is_ok();
    let (h1, h2) = if valid_turn {
        (&source_turn_id[..8], &source_turn_id[9..13])
    } else {
        (&hash[..8], &hash[8..12])
    };
    let variant = match hash.as_bytes().get(16).copied().unwrap_or(b'8') % 4 {
        0 => '8',
        1 => '9',
        2 => 'a',
        _ => 'b',
    };
    format!(
        "{h1}-{h2}-7{}-{variant}{}-{}",
        &hash[12..15],
        &hash[17..20],
        &hash[20..32]
    )
}

async fn bind(
    context: ToolContext<'_, '_>,
    source_turn_id: String,
    item: DurableTaskBindingItem,
) -> ToolOutput {
    let Some(call_number) = context.run.calls.of(&context.call_ref.call_id) else {
        return ToolOutput::failed(
            ToolErrorCode::AgentsfleetdRefused,
            "Cannot record durable task binding without an open tool call number.",
        );
    };
    let operation_id = call_operation_id(&source_turn_id, &context.call_ref.call_id, call_number);
    let input = match planned(source_turn_id, operation_id, item) {
        Ok(input) => input,
        Err(refused) => return refused,
    };
    answered_with(
        context.run.verbs.durable_task_bindings(input).await,
        |response| ToolOutput::succeeded(sentence(&response)),
    )
}

/// The binding of `item` under `source_turn_id` and `operation_id`, or the bound it breaks.
fn planned(
    source_turn_id: String,
    operation_id: String,
    item: DurableTaskBindingItem,
) -> Result<DurableTaskBindingsInput, ToolOutput> {
    let refused = |reason: String| ToolOutput::failed(ToolErrorCode::InvalidArguments, &reason);
    // The run's fence is the supervisor's to add: a tool never holds it.
    let input = DurableTaskBindingsInput {
        fencing_token: 0,
        source_turn_id,
        operation_id,
        items: vec![item],
    };
    input
        .validate()
        .map_err(|report| refused(report.to_string()))?;
    Ok(input)
}

/// What the model reads once the daemon bound the item.
fn sentence(response: &DurableTaskBindingsResponse<'_>) -> String {
    let Some(bound) = response.items.first() else {
        return "agentsfleetd bound nothing for this call".to_owned();
    };
    let task = bound.durable_task_id.as_deref().unwrap_or("the task");
    match (bound.action, response.replayed) {
        (DurableTaskInputAction::NewWork, false) => format!(
            "Started task {task}. Its first run follows this one, and it is judged done against \
             its statements; this run goes on as before."
        ),
        (DurableTaskInputAction::NewWork, true) => {
            format!("This call already started task {task}; it is the same task.")
        }
        (DurableTaskInputAction::Steer, false) => {
            format!("Handed this text to task {task}; it reads it at its next step.")
        }
        (DurableTaskInputAction::Steer, true) => {
            format!("This text was already handed to task {task}.")
        }
    }
}

#[cfg(test)]
mod source_and_id_tests;
#[cfg(test)]
mod tests;
