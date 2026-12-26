//! A run's task tools bind model-written work or input text to durable tasks, keyed per call.

use garde::Validate;
use serde::{Deserialize, Serialize};

/// What a bound item does to durable work.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DurableTaskInputAction {
    /// Apply fleet-written guidance to an existing task.
    Steer,
    /// Start a new task.
    NewWork,
}

impl DurableTaskInputAction {
    /// The stored `fleet.task_items.action` spelling.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Steer => "steer",
            Self::NewWork => "new_work",
        }
    }
}

/// Requested target; the daemon resolves its authority and exact remote identity.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum DurableTaskRequestedTarget {
    /// API-only work has no mandatory repository checkout or GitHub grant.
    ApiOnly,
    /// Existing-PR work must name an exact human-assigned same-repository PR.
    ExistingPr {
        /// Repository inside the fleet's approved GitHub grant.
        #[garde(
            length(chars, min = 3, max = af_validate::TEXT_MAX_CHARS),
            pattern(r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$")
        )]
        repository: String,
        /// Exact open PR requested by the person.
        #[garde(range(min = 1))]
        number: u32,
    },
}

/// One model-written durable task binding: a new task with its completion
/// statements, or steering text for an unfinished task.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum DurableTaskBindingItem {
    /// Start a task whose objective is written by the fleet's model.
    NewWork {
        /// Compact label shown in the fleet's task list and conversation blocks.
        #[garde(
            length(chars, min = 1, max = af_validate::TEXT_MAX_CHARS),
            custom(af_validate::nul_free)
        )]
        title: String,
        /// Objective the task works toward, bounded by the run frame.
        #[garde(
            length(bytes, min = 1, max = crate::protocol::MESSAGE_BYTES_MAX),
            custom(af_validate::nul_free)
        )]
        objective: String,
        /// What the task works on; the daemon resolves its authority.
        #[garde(dive)]
        target: DurableTaskRequestedTarget,
        /// At least one statement, each with a unique id.
        #[garde(length(min = 1), dive, custom(super::unique_statement_ids))]
        statements: Vec<super::DurableTaskStatement>,
    },
    /// Hand fleet-written text to an unfinished task of the same fleet.
    Steer {
        /// The unfinished task receiving the input.
        #[garde(length(bytes, min = 36, max = 36), pattern(r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-7[0-9a-fA-F]{3}-[89aAbB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$"))]
        durable_task_id: String,
        /// Text the task reads on its next step, bounded by the run frame.
        #[garde(
            length(bytes, min = 1, max = crate::protocol::MESSAGE_BYTES_MAX),
            custom(af_validate::nul_free)
        )]
        text: String,
    },
}

impl DurableTaskBindingItem {
    /// What the item does, as its stored `action` spells it.
    #[must_use]
    pub const fn action(&self) -> DurableTaskInputAction {
        match self {
            Self::NewWork { .. } => DurableTaskInputAction::NewWork,
            Self::Steer { .. } => DurableTaskInputAction::Steer,
        }
    }

    /// The text written for the task (`objective` for new work, `text` for steer).
    #[must_use]
    pub fn text(&self) -> &str {
        match self {
            Self::NewWork { objective, .. } => objective,
            Self::Steer { text, .. } => text,
        }
    }
}

/// Bind one tool call's item under the run's source turn.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct DurableTaskBindingsInput {
    /// Current thread fence.
    #[garde(skip)]
    pub fencing_token: u64,
    /// The admitted source turn: a person's message or a task stop report.
    #[garde(length(bytes, min = 36, max = 36), pattern(r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-7[0-9a-fA-F]{3}-[89aAbB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$"))]
    pub source_turn_id: String,
    /// Stable per-call idempotency key; one source turn may carry several calls.
    #[garde(length(bytes, min = 36, max = 36), pattern(r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-7[0-9a-fA-F]{3}-[89aAbB][0-9a-fA-F]{3}-[0-9a-fA-F]{12}$"))]
    pub operation_id: String,
    /// The one item this tool call binds.
    // limit: DT11
    #[garde(length(min = 1, max = 1), dive)]
    pub items: Vec<DurableTaskBindingItem>,
}

impl DurableTaskBindingsInput {
    /// Stable meaning excludes the run fence, which grants no replay authority.
    #[must_use]
    pub fn interpretation(&self) -> impl Serialize + '_ {
        (&self.source_turn_id, &self.operation_id, &self.items)
    }
}

/// One accepted immutable item and the task it bound.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableTaskItemBinding {
    /// Native immutable item `UUIDv7`.
    pub item_id: String,
    /// The task the item started or steers.
    pub durable_task_id: Option<String>,
    /// Current native generation, including a wake caused by this input.
    pub durable_task_generation: Option<u64>,
    /// What the item did.
    pub action: DurableTaskInputAction,
    /// Whether the current run may apply this input at its next safe boundary.
    pub applies_here: bool,
    /// Native FIFO cursor for an accepted existing-task input.
    pub input_sequence: Option<u64>,
}

/// Complete message receipt, stable across lost acknowledgements.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DurableTaskBindingsResponse<'a> {
    /// Accepted immutable items in their original order.
    pub items: Vec<DurableTaskItemBinding>,
    /// Current run objective after binding, with native target and recovery state.
    #[serde(borrow)]
    pub current_durable_task: Option<super::DurableTaskContext<'a>>,
    /// Current run's immutable ceiling after native task binding.
    #[serde(
        default,
        with = "crate::instant::option",
        skip_serializing_if = "Option::is_none"
    )]
    pub execution_deadline: Option<jiff::Timestamp>,
    /// True when no new item, task, input or continuation was allocated.
    pub replayed: bool,
}

impl DurableTaskBindingsResponse<'_> {
    /// Keep the native acknowledgement without retaining the transport buffer.
    #[must_use]
    pub fn into_owned(self) -> DurableTaskBindingsResponse<'static> {
        DurableTaskBindingsResponse {
            items: self.items,
            current_durable_task: self
                .current_durable_task
                .map(super::DurableTaskContext::into_owned),
            execution_deadline: self.execution_deadline,
            replayed: self.replayed,
        }
    }
}
