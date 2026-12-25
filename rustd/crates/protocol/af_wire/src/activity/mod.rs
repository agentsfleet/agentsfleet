//! The live-tail progress frames a run streams while it works.
//!
//! Ephemeral and best-effort: a dropped frame is cosmetic. The durable system of
//! record is the report. Arguments are redacted runner-side before they reach
//! this type, so resolved secret bytes never cross this boundary.

use std::borrow::Cow;

use af_validate::TEXT_MAX_CHARS;
use garde::Validate;
use serde::{Deserialize, Serialize};

use crate::tool_trace::{FileChange, ToolCallStatus, WebSource, changes_fit, edge_fits};

mod durable_task;
mod process;
pub use durable_task::{
    DurableTaskActivity, DurableTaskActivityHistory, DurableTaskActivityOperation,
    DurableTaskActivityPhase, DurableTaskActivityRecord, DurableTaskTransferBytes,
};
pub use process::{ProcessExited, ProcessStarted};

/// A tool call started. `args_redacted` contains JSON text with secret values masked, never
/// the resolved secrets.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ToolCallStarted<'a> {
    /// Which tool.
    #[serde(borrow)]
    #[garde(skip)]
    pub name: Cow<'a, str>,
    /// The redacted arguments.
    #[serde(borrow)]
    #[garde(skip)]
    pub args_redacted: Cow<'a, str>,
    /// Which call of the run this frame belongs to, never empty: every frame
    /// of one call carries the same value.
    #[serde(borrow)]
    #[garde(length(chars, min = 1, max = TEXT_MAX_CHARS))]
    pub call_id: Cow<'a, str>,
}

/// Which part of the model's output a streamed chunk carries: the answer, or
/// the model's reasoning before it.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StreamTextKind {
    /// User-visible answer text from a provider field.
    Answer,
    /// Reasoning text from a dedicated provider field.
    Reasoning,
}

/// The fleet produced output.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FleetResponseChunk<'a> {
    /// The text produced.
    #[serde(borrow)]
    pub text: Cow<'a, str>,
    /// Whether the text is the answer or the model's reasoning.
    pub text_kind: StreamTextKind,
    /// Present only on the first safe output chunk; relative to agent runtime invocation.
    #[serde(default)]
    pub first_chunk_after_ms: Option<u64>,
    /// True only for the first delivered chunk of an intact model pass.
    #[serde(default)]
    pub stream_start: bool,
    /// False once a runner lost an earlier chunk in this model pass.
    #[serde(default)]
    pub stream_contiguous: bool,
    /// Zero-based output position for detecting loss after the child pipe.
    #[serde(default)]
    pub stream_seq: u64,
}

/// A tool call finished.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ToolCallCompleted<'a> {
    /// Which tool.
    #[serde(borrow)]
    #[garde(skip)]
    pub name: Cow<'a, str>,
    /// How long it took, in milliseconds.
    #[garde(skip)]
    pub ms: i64,
    /// Which call of the run this frame belongs to, never empty: every frame
    /// of one call carries the same value.
    #[serde(borrow)]
    #[garde(length(chars, min = 1, max = TEXT_MAX_CHARS))]
    pub call_id: Cow<'a, str>,
    /// How the call ended.
    #[garde(skip)]
    pub status: ToolCallStatus,
    /// The output's first lines, at most 5 lines and 1024 bytes, ending with
    /// `…` when the bytes cut them.
    // Judged by `ActivityFrame::outcome_usable`, through the `edge_fits` the
    // stored trace and the runner share, rather than declared twice.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub output_head: Option<Cow<'a, str>>,
    /// The output's last lines, at most 5 lines and 1024 bytes, starting with
    /// `…` when the bytes cut them.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub output_tail: Option<Cow<'a, str>>,
    /// How many lines the whole output had.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub output_line_count: Option<u64>,
    /// The process's exit code, for a call that ran one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[garde(skip)]
    pub exit_code: Option<i32>,
    /// For an edit: each file it changed and the lines it added and removed,
    /// at most 64. Absent for any other call, and for an edit that failed.
    // Judged by `ActivityFrame::outcome_usable`, beside the edges.
    #[serde(borrow, default, skip_serializing_if = "Vec::is_empty")]
    #[garde(skip)]
    pub changes: Vec<FileChange<'a>>,
    /// Pages returned by this call, in their original order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[garde(dive)]
    pub sources: Vec<WebSource>,
}

/// A long-running tool is still working, so a reader's spinner survives it.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(deny_unknown_fields)]
pub struct ToolCallProgress<'a> {
    /// Which tool.
    #[serde(borrow)]
    #[garde(skip)]
    pub name: Cow<'a, str>,
    /// How long it has been running, in milliseconds.
    #[garde(skip)]
    pub elapsed_ms: i64,
    /// Which call of the run this frame belongs to, never empty: every frame
    /// of one call carries the same value.
    #[serde(borrow)]
    #[garde(length(chars, min = 1, max = TEXT_MAX_CHARS))]
    pub call_id: Cow<'a, str>,
}

/// One progress frame.
//
// The variant name IS the wire discriminator, so the enum is the single source
// for the vocabulary and there are no re-spelled kind strings. Each payload is
// a named struct rather than an inline variant body — the encoding is identical
// either way, and the named form is what lets each payload carry its own
// fixture.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Validate)]
#[serde(rename_all = "snake_case")]
pub enum ActivityFrame<'a> {
    /// A physical intent/goal decision has started.
    DurableTaskDecisionStarted(#[garde(dive)] DurableTaskActivity),
    /// Its original-owner receipt is recorded or unavailable.
    DurableTaskDecisionCompleted(#[garde(dive)] DurableTaskActivity),
    /// Encrypted recovery is preparing, transferring or committed.
    DurableTaskTransferProgress(#[garde(dive)] DurableTaskActivity),
    /// The root conversation is summarizing or continuing after a checkpoint.
    ContextProgress(#[garde(dive)] crate::context::ContextProgress),
    /// A tool call began.
    #[serde(borrow)]
    ToolCallStarted(#[garde(dive)] ToolCallStarted<'a>),
    /// The fleet produced output.
    #[serde(borrow)]
    FleetResponseChunk(#[garde(skip)] FleetResponseChunk<'a>),
    /// A tool call finished.
    #[serde(borrow)]
    ToolCallCompleted(#[garde(dive)] ToolCallCompleted<'a>),
    /// A long-running tool is still working.
    #[serde(borrow)]
    ToolCallProgress(#[garde(dive)] ToolCallProgress<'a>),
    /// A guest command auto-backgrounded into its own sub-cgroup.
    #[serde(borrow)]
    ProcessStarted(#[garde(dive)] ProcessStarted<'a>),
    /// A background guest process terminated.
    #[serde(borrow)]
    ProcessExited(#[garde(dive)] ProcessExited<'a>),
}

impl ActivityFrame<'_> {
    /// The small public task fact retained alongside the existing event.
    #[must_use]
    pub fn durable_task_activity(&self) -> Option<DurableTaskActivityRecord> {
        match self {
            Self::DurableTaskDecisionStarted(progress) => Some(
                DurableTaskActivityRecord::DurableTaskDecisionStarted(progress.clone()),
            ),
            Self::DurableTaskDecisionCompleted(progress) => Some(
                DurableTaskActivityRecord::DurableTaskDecisionCompleted(progress.clone()),
            ),
            Self::DurableTaskTransferProgress(progress) => Some(
                DurableTaskActivityRecord::DurableTaskTransferProgress(progress.clone()),
            ),
            Self::ContextProgress(_)
            | Self::ToolCallStarted(_)
            | Self::FleetResponseChunk(_)
            | Self::ToolCallCompleted(_)
            | Self::ToolCallProgress(_)
            | Self::ProcessStarted(_)
            | Self::ProcessExited(_) => None,
        }
    }

    /// The call a tool frame names, if it names one.
    #[must_use]
    pub fn call_id(&self) -> Option<&str> {
        match self {
            Self::ToolCallStarted(body) => Some(&body.call_id),
            Self::ToolCallProgress(body) => Some(&body.call_id),
            Self::ToolCallCompleted(body) => Some(&body.call_id),
            Self::FleetResponseChunk(_)
            | Self::ContextProgress(_)
            | Self::DurableTaskDecisionStarted(_)
            | Self::DurableTaskDecisionCompleted(_)
            | Self::DurableTaskTransferProgress(_)
            | Self::ProcessStarted(_)
            | Self::ProcessExited(_) => None,
        }
    }

    /// Whether a completion's output edges and changes, if any, fit the
    /// bounds a stored trace holds them to. Every other frame carries
    /// neither.
    #[must_use]
    pub fn outcome_usable(&self) -> bool {
        let Self::ToolCallCompleted(body) = self else {
            return true;
        };
        let edges = [body.output_head.as_deref(), body.output_tail.as_deref()];
        edges.into_iter().flatten().all(edge_fits)
            && changes_fit(&body.changes)
            && crate::tool_trace::source_scope(
                &body.name,
                body.status == ToolCallStatus::Succeeded,
                &body.sources,
            )
    }
}

/// A batch of best-effort activity frames sent on the native activity stream.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActivityRequest<'a> {
    /// The frames being forwarded.
    #[serde(borrow)]
    pub frames: Vec<ActivityFrame<'a>>,
}

#[cfg(test)]
mod tests;
