//! The vocabulary bridge: one runner frame as the dashboard's channel carries it.
//!
//! Split from [`super`], which authorizes and publishes; this decides only the
//! shape a frame takes on the fleet's tail subject.
//!
//! Call ids are published fenced, `{fence}:{call_id}`; why is
//! `run/tool_trace/mod.rs`'s to say, because the stored trace uses the same ids.

use af_core::id::Uuid7;
use af_wire::activity::ActivityFrame;
use af_wire::tool_trace::{FileChange, ToolCallStatus, WebSource, fenced_call_id};
use serde::Serialize;
use serde_json::value::RawValue;

use super::Target;

/// Every output frame carries a daemon-owned fence, including future variants.
#[derive(Debug, Serialize)]
pub(super) struct Published<'a> {
    #[serde(flatten)]
    frame: Frame<'a>,
    #[serde(serialize_with = "decimal")]
    fencing_token: i64,
}

fn decimal<S: serde::Serializer, T: std::fmt::Display>(
    value: &T,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    serializer.collect_str(value)
}

/// One frame as the dashboard reads it.
///
/// Tagged by `kind`, which is the discriminator `events.ts` switches on. The
/// payload field names are the ones it reads, so renaming one is a dashboard
/// change.
#[derive(Debug, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum Frame<'a> {
    DurableTaskDecisionStarted {
        turn_id: &'a Uuid7,
        progress: &'a af_wire::activity::DurableTaskActivity,
    },
    DurableTaskDecisionCompleted {
        turn_id: &'a Uuid7,
        progress: &'a af_wire::activity::DurableTaskActivity,
    },
    DurableTaskTransferProgress {
        turn_id: &'a Uuid7,
        progress: &'a af_wire::activity::DurableTaskActivity,
    },
    ContextProgress {
        turn_id: &'a Uuid7,
        #[serde(flatten)]
        progress: af_wire::context::ContextProgress,
    },
    ToolCallStarted {
        turn_id: &'a Uuid7,
        name: &'a str,
        /// Spliced in verbatim, NOT re-encoded — see [`Published::of`].
        args_redacted: &'a RawValue,
        call_id: String,
    },
    ToolCallProgress {
        turn_id: &'a Uuid7,
        name: &'a str,
        elapsed_ms: i64,
        call_id: String,
    },
    /// The one rename in the bridge: `fleet_response_chunk` on the wire.
    #[serde(rename = "chunk")]
    Chunk {
        turn_id: &'a Uuid7,
        text: &'a str,
        text_kind: af_wire::activity::StreamTextKind,
        /// A subscriber trusts raw model text only from this first frame.
        stream_start: bool,
        /// A dropped runner chunk makes later bytes unsafe to classify.
        stream_contiguous: bool,
        /// Zero-based output position, retained across lossy forwarding.
        stream_seq: u64,
    },
    ToolCallCompleted {
        turn_id: &'a Uuid7,
        name: &'a str,
        ms: i64,
        call_id: String,
        status: ToolCallStatus,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_head: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_tail: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_line_count: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
        /// An edit's files and the lines each gained and lost.
        #[serde(skip_serializing_if = "<[_]>::is_empty")]
        changes: &'a [FileChange<'a>],
        #[serde(skip_serializing_if = "<[_]>::is_empty")]
        sources: &'a [WebSource],
    },
    ProcessStarted {
        turn_id: &'a Uuid7,
        parent_lane_id: &'a str,
        process_id: &'a str,
        command: &'a str,
        daemon: bool,
        role: &'a str,
        workspace_mode: &'a str,
        status: &'a str,
    },
    ProcessExited {
        turn_id: &'a Uuid7,
        parent_lane_id: &'a str,
        process_id: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        exit_code: Option<i32>,
        exit_kind: &'a str,
        elapsed_ms: u64,
        daemon: bool,
        role: &'a str,
        workspace_mode: &'a str,
        status: &'a str,
    },
}

impl<'a> Published<'a> {
    /// The dashboard's shape for one wire frame.
    ///
    /// Total over [`ActivityFrame`], so a frame variant added upstream fails to
    /// compile here until its channel name is decided — which is the reason
    /// this is a match rather than a serde re-tag.
    ///
    /// # Errors
    /// Reports arguments that are not well-formed JSON. Only the started frame
    /// can fail, because it is the only one carrying a nested document.
    pub(super) fn of(
        target: &'a Target,
        frame: &'a ActivityFrame<'a>,
    ) -> Result<Self, serde_json::Error> {
        let turn_id = &target.turn_id;
        let call_id = |call: &str| fenced_call_id(target.fence, call);
        let frame = match frame {
            ActivityFrame::DurableTaskDecisionStarted(progress) => {
                Frame::DurableTaskDecisionStarted { turn_id, progress }
            }
            ActivityFrame::DurableTaskDecisionCompleted(progress) => {
                Frame::DurableTaskDecisionCompleted { turn_id, progress }
            }
            ActivityFrame::DurableTaskTransferProgress(progress) => {
                Frame::DurableTaskTransferProgress { turn_id, progress }
            }
            ActivityFrame::ContextProgress(progress) => Frame::ContextProgress {
                turn_id,
                progress: *progress,
            },
            ActivityFrame::ToolCallStarted(body) => Frame::ToolCallStarted {
                turn_id,
                name: &body.name,
                args_redacted: serde_json::from_str(&body.args_redacted)?,
                call_id: call_id(&body.call_id),
            },
            ActivityFrame::ToolCallProgress(body) => Frame::ToolCallProgress {
                turn_id,
                name: &body.name,
                elapsed_ms: body.elapsed_ms,
                call_id: call_id(&body.call_id),
            },
            ActivityFrame::FleetResponseChunk(body) => Frame::Chunk {
                turn_id,
                text: &body.text,
                text_kind: body.text_kind,
                stream_start: body.stream_start && body.stream_seq == 0 && target.timing_eligible,
                stream_contiguous: body.stream_contiguous && target.timing_eligible,
                stream_seq: body.stream_seq,
            },
            ActivityFrame::ToolCallCompleted(body) => Frame::ToolCallCompleted {
                turn_id,
                name: &body.name,
                ms: body.ms,
                call_id: call_id(&body.call_id),
                status: body.status,
                output_head: body.output_head.as_deref(),
                output_tail: body.output_tail.as_deref(),
                output_line_count: body.output_line_count,
                exit_code: body.exit_code,
                changes: &body.changes,
                sources: &body.sources,
            },
            ActivityFrame::ProcessStarted(body) => Frame::ProcessStarted {
                turn_id,
                parent_lane_id: &body.parent_lane_id,
                process_id: &body.process_id,
                command: &body.command,
                daemon: body.daemon,
                role: &body.role,
                workspace_mode: &body.workspace_mode,
                status: &body.status,
            },
            ActivityFrame::ProcessExited(body) => Frame::ProcessExited {
                turn_id,
                parent_lane_id: &body.parent_lane_id,
                process_id: &body.process_id,
                exit_code: body.exit_code,
                exit_kind: &body.exit_kind,
                elapsed_ms: body.elapsed_ms,
                daemon: body.daemon,
                role: &body.role,
                workspace_mode: &body.workspace_mode,
                status: &body.status,
            },
        };
        Ok(Self {
            frame,
            fencing_token: target.fence,
        })
    }
}
