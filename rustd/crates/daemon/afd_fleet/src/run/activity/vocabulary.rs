//! Every frame the activity channel publishes, rendered, for the suite that
//! grades the published stream description against them.
//!
//! The description a client reads names each frame kind; the generated
//! document lives in `afd_api`, which this crate cannot depend on, so the
//! rendered frames are handed across instead. [`slot`] is an exhaustive match
//! over [`ActivityFrame`]: a new variant does not compile here until it has a
//! slot, and the grading suite fails until [`one_of_each`] builds it.

use std::borrow::Cow;

use af_wire::activity::{
    ActivityFrame, FleetResponseChunk, ProcessExited, ProcessStarted, ToolCallCompleted,
    ToolCallProgress, ToolCallStarted,
};
use serde_json::Value;

use super::Target;
use super::published::Published;

/// How many variants [`ActivityFrame`] has: one per slot `slot` hands out.
pub const ACTIVITY_VARIANTS: usize = 10;

/// The tool every sample frame names.
const TOOL: Cow<'static, str> = Cow::Borrowed("shell");

/// The call id every sample tool frame carries, so the published id shows.
const CALL: Cow<'static, str> = Cow::Borrowed("1");

/// One frame as the runner sends it and as the channel publishes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedFrame {
    /// Which [`ActivityFrame`] variant it is, below [`ACTIVITY_VARIANTS`].
    pub slot: usize,
    /// The frame as the runner sends it on the wire.
    pub sent: Value,
    /// The frame as the dashboard's channel carries it.
    pub published: Value,
}

/// One frame of every kind, rendered under `target`.
///
/// # Errors
/// Reports a sample that does not serialize, which no sample here does.
pub fn rendered_frames(target: &Target) -> serde_json::Result<Vec<RenderedFrame>> {
    one_of_each()
        .iter()
        .map(|frame| {
            Ok(RenderedFrame {
                slot: slot(frame),
                sent: serde_json::to_value(frame)?,
                published: serde_json::to_value(Published::of(target, frame)?)?,
            })
        })
        .collect()
}

/// Which variant `frame` is. The guard, not the source of the kinds.
const fn slot(frame: &ActivityFrame<'_>) -> usize {
    match frame {
        ActivityFrame::ToolCallStarted(_) => 0,
        ActivityFrame::FleetResponseChunk(_) => 1,
        ActivityFrame::ToolCallCompleted(_) => 2,
        ActivityFrame::ToolCallProgress(_) => 3,
        ActivityFrame::ContextProgress(_) => 4,
        ActivityFrame::DurableTaskDecisionStarted(_) => 5,
        ActivityFrame::DurableTaskDecisionCompleted(_) => 6,
        ActivityFrame::DurableTaskTransferProgress(_) => 7,
        ActivityFrame::ProcessStarted(_) => 8,
        ActivityFrame::ProcessExited(_) => 9,
    }
}

/// One frame of each kind, the smallest each can be.
fn one_of_each() -> [ActivityFrame<'static>; ACTIVITY_VARIANTS] {
    let progress = af_wire::activity::DurableTaskActivity {
        activity_id: "019a42b0-0000-7000-8000-000000000123".to_owned(),
        durable_task_id: None,
        source_turn_id: None,
        operation: af_wire::activity::DurableTaskActivityOperation::Goal,
        phase: af_wire::activity::DurableTaskActivityPhase::Starting,
        provider: Some("typesafe".to_owned()),
        model: Some("jev-latest".to_owned()),
        completed: 0,
        total: None,
        bytes: None,
        sequence: None,
    };
    [
        ActivityFrame::DurableTaskDecisionStarted(progress.clone()),
        ActivityFrame::DurableTaskDecisionCompleted(progress.clone()),
        ActivityFrame::DurableTaskTransferProgress(progress),
        ActivityFrame::ToolCallStarted(ToolCallStarted {
            name: TOOL,
            args_redacted: Cow::Borrowed("{}"),
            call_id: CALL,
        }),
        ActivityFrame::FleetResponseChunk(FleetResponseChunk {
            text: TOOL,
            text_kind: af_wire::activity::StreamTextKind::Answer,
            first_chunk_after_ms: None,
            stream_start: false,
            stream_contiguous: false,
            stream_seq: 0,
        }),
        ActivityFrame::ToolCallCompleted(ToolCallCompleted {
            name: TOOL,
            ms: 0,
            call_id: CALL,
            status: af_wire::tool_trace::ToolCallStatus::Succeeded,
            output_head: None,
            output_tail: None,
            output_line_count: None,
            exit_code: None,
            sources: Vec::new(),
            changes: Vec::new(),
        }),
        ActivityFrame::ToolCallProgress(ToolCallProgress {
            name: TOOL,
            elapsed_ms: 0,
            call_id: CALL,
        }),
        ActivityFrame::ContextProgress(af_wire::context::ContextProgress {
            generation: 1,
            state: af_wire::context::ContextState::Summarizing,
        }),
        ActivityFrame::ProcessStarted(ProcessStarted {
            process_id: Cow::Borrowed("1"),
            parent_lane_id: Cow::Borrowed("019a42b0-0000-7000-8000-000000000123"),
            command: Cow::Borrowed("cargo test"),
            daemon: false,
            role: Cow::Borrowed("root"),
            workspace_mode: Cow::Borrowed("root"),
            status: Cow::Borrowed("running"),
        }),
        ActivityFrame::ProcessExited(ProcessExited {
            process_id: Cow::Borrowed("1"),
            parent_lane_id: Cow::Borrowed("019a42b0-0000-7000-8000-000000000123"),
            exit_code: Some(0),
            exit_kind: Cow::Borrowed("exited"),
            elapsed_ms: 420,
            daemon: false,
            role: Cow::Borrowed("root"),
            workspace_mode: Cow::Borrowed("root"),
            status: Cow::Borrowed("exited"),
        }),
    ]
}
