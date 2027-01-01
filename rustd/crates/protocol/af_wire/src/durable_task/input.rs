//! Run-scoped human input reads are separate from durable consumption receipts.

use garde::Validate;
use serde::{Deserialize, Serialize};

/// Read a bounded page of human inputs using the current run and recovery cursor.
#[cfg_attr(
    feature = "openapi",
    derive(utoipa::ToSchema, utoipa::IntoParams),
    into_params(parameter_in = Query)
)]
#[derive(Debug, Clone, Deserialize, Serialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct DurableTaskInputsQuery {
    /// Current native run fence.
    #[garde(range(max = i64::MAX.unsigned_abs()))]
    pub fencing_token: u64,
    /// Opaque ascending boundary returned by the previous input page.
    #[garde(inner(length(chars, max = af_validate::TEXT_MAX_CHARS)))]
    pub starting_after: Option<String>,
    /// Task-local position already present in this worker's recovered/current history.
    #[serde(default)]
    #[garde(inner(range(max = i64::MAX.unsigned_abs())))]
    pub after_input_sequence: Option<u64>,
    /// Complete messages per safe boundary; the daemon serves at most its
    /// policy's input batch.
    #[serde(default = "input_page_size")]
    #[garde(range(min = 1))]
    pub limit: u32,
}

const fn input_page_size() -> u32 {
    4
}

/// One complete saved human message; reading never consumes it.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DurableTaskHumanInput {
    /// Native source turn identity used for decision and consumption.
    pub source_turn_id: String,
    /// Native FIFO position, independent of task-local input positions.
    pub sequence: u64,
    /// Complete user text; never a truncated interpretation.
    pub message: String,
    /// Already accepted meaning; recovery must answer it without reclassification.
    pub accepted: Option<DurableTaskAcceptedInterpretation>,
}

/// Pull request target summary carried on an unfinished task record.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableTaskCandidatePullRequest {
    /// Repository slug (`owner/name`).
    pub repository: String,
    /// Pull request number.
    pub number: u32,
    /// Public pull request URL.
    pub url: String,
}

/// A fleet's unfinished task record: what a chat run reads to route messages
/// and answer status questions without touching any task.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableTaskInputCandidate {
    /// Native task identity.
    pub durable_task_id: String,
    /// User-facing compact objective name.
    pub title: String,
    /// Current durable state.
    pub state: super::DurableTaskState,
    /// Current native generation, required for an accepted steer.
    pub generation: u64,
    /// Linked pull request, when the task targets an existing pull request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<DurableTaskCandidatePullRequest>,
    /// Latest confirmed published commit, when the task has published.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_commit: Option<String>,
    /// Latest recorded check runs on the task's waited head.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<super::DurableTaskCheck>,
    /// Answer recorded by the task's most recent finished run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_answer: Option<String>,
    /// True when the task has a committed, readable workspace checkpoint.
    #[serde(default)]
    pub checkpoint_available: bool,
}

/// A finished durable task whose latest workspace checkpoint is still readable.
// Rendered for chat runs so the model knows task files live in the task's
// isolated sandbox rather than `/workspace`; retention follows FS10.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompletedDurableTaskSummary {
    /// Native task identity.
    pub durable_task_id: String,
    /// User-facing compact objective name.
    pub title: String,
    /// Terminal durable state (`done` or `cancelled`).
    pub state: super::DurableTaskState,
    /// Latest confirmed published commit, when the task published to GitHub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_commit: Option<String>,
}

/// Complete bounded messages and eligible current work from the same run scope.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DurableTaskInputsResponse<'a> {
    /// Native turn owned by this run, including signed continuation events.
    pub source_turn_id: String,
    /// Complete current human message, absent for native machine continuations.
    /// Its presence is established from native turn authority.
    pub current_message: Option<String>,
    /// Ascending native message order.
    pub inputs: Vec<DurableTaskHumanInput>,
    /// Accepted meaning not yet incorporated by the current native task cursor.
    pub accepted_inputs: Vec<DurableTaskAcceptedInput>,
    /// Current native objective and recovery pointer, including after interpretation replay.
    #[serde(borrow)]
    pub current_durable_task: Option<super::DurableTaskContext<'a>>,
    /// Immutable ceiling read with this run's current native ownership.
    #[serde(
        default,
        with = "crate::instant::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub execution_deadline: Option<jiff::Timestamp>,
    /// Current turn's complete saved meaning, including a conversation-only replay.
    pub current_interpretation: Option<DurableTaskAcceptedInterpretation>,
    /// Unfinished native objectives visible to this turn.
    pub durable_tasks: Vec<DurableTaskInputCandidate>,
    /// Absent when no next eligible input exists.
    pub next_cursor: Option<String>,
}

impl DurableTaskInputsResponse<'_> {
    /// Retain native recovery state after the private HTTP response is wiped.
    #[must_use]
    pub fn into_owned(self) -> DurableTaskInputsResponse<'static> {
        DurableTaskInputsResponse {
            source_turn_id: self.source_turn_id,
            current_message: self.current_message,
            inputs: self.inputs,
            accepted_inputs: self.accepted_inputs,
            current_durable_task: self
                .current_durable_task
                .map(super::DurableTaskContext::into_owned),
            execution_deadline: self.execution_deadline,
            current_interpretation: self.current_interpretation,
            durable_tasks: self.durable_tasks,
            next_cursor: self.next_cursor,
        }
    }
}

/// Complete immutable source interpretation, retained independently of a worker.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DurableTaskAcceptedInterpretation {
    /// Original admitted source.
    pub source_turn_id: String,
    /// Complete original human text.
    pub message: String,
    /// Native item identities in creation order.
    pub items: Vec<DurableTaskRecoveredItem>,
}

/// An accepted item and its already confirmed original reply, if any.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DurableTaskRecoveredItem {
    /// Native current association; no new work is authorized by reading it.
    pub binding: super::DurableTaskItemBinding,
    /// Exact accepted byte slice.
    pub accepted_text: String,
    /// Immutable accepted interpretation.
    pub interpretation: String,
    /// Confirmed original response; absent means the item still needs an answer.
    pub response_text: Option<String>,
}

/// Recovery receipt for an acknowledged interpretation whose worker was lost.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DurableTaskAcceptedInput {
    /// Original native turn, retained even after queue settlement.
    pub source_turn_id: String,
    /// Immutable interpreted item.
    pub item_id: String,
    /// Current task and generation that may apply this input.
    pub durable_task: super::DecisionDurableTaskVersion,
    /// Strict task-local input order.
    pub sequence: u64,
    /// Accepted native action.
    pub action: super::DurableTaskInputAction,
    /// Exact text the fleet wrote for this task.
    pub accepted_text: String,
    /// Accepted interpretation, never recomputed after recovery.
    pub interpretation: String,
    /// Already incorporated natively; recovery restores meaning without applying it twice.
    pub applied: bool,
    /// Confirmed original answer when available, independent of the lost local history.
    pub response_text: Option<String>,
}
