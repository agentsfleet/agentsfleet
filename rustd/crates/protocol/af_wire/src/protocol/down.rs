//! Correlated answers preserve each service's complete response.

use std::borrow::Cow;
use std::num::NonZeroU64;

use serde::{Deserialize, Serialize};

use super::StreamKind;
use crate::fold::FoldResponse;
use crate::report::{RenewResponse, ReportResponse};
use crate::run::TaggedRun;
use crate::runner::HeartbeatResponse;

/// A domain answer or a classified refusal, without optional success fields.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case", deny_unknown_fields)]
pub enum Answer<'a, T> {
    /// The full response, including any usage acknowledgement.
    Ok {
        /// Complete service response.
        response: T,
    },
    /// The caller uses this classification to retry or return a refusal.
    Refused {
        /// Registered domain refusal code.
        #[serde(borrow)]
        error_code: Cow<'a, str>,
        /// Safe explanation for a person; agents branch on code and retryable.
        #[serde(borrow)]
        detail: Cow<'a, str>,
        /// Whether a later attempt can help.
        retryable: bool,
    },
}

/// An independent answer for each run in a renewal batch.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RenewalAnswer<'a> {
    /// Run to which this answer and usage acknowledgement apply.
    #[serde(borrow)]
    pub run_id: Cow<'a, str>,
    /// Complete renewal response or refusal.
    #[serde(borrow)]
    pub answer: Answer<'a, RenewResponse>,
}

/// Every daemon message on the runner session.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Down<'a> {
    /// The runner records both owners before allowing the durable change.
    Prepared {
        /// Identifier of the opening hello.
        request_id: NonZeroU64,
        /// Prospective owner for this physical connection.
        #[serde(borrow)]
        connection_id: Cow<'a, str>,
        /// Owner observed during the guarded read, if this host has had one.
        #[serde(borrow)]
        previous_connection_id: Option<Cow<'a, str>>,
    },
    /// The connection owns this runner and has rebuilt its live runs.
    Welcome {
        /// Identifier of the opening hello.
        request_id: NonZeroU64,
        /// Authoritative connection owner for secondary-kind binding.
        #[serde(borrow)]
        connection_id: Cow<'a, str>,
        /// Interval the runner must use for liveness reports.
        heartbeat_interval_ms: u32,
        /// Largest frame on the work, reports and progress streams.
        ///
        /// Absent from a daemon that predates it; a runner then keeps
        /// [`super::MESSAGE_BYTES_MAX`].
        #[serde(default = "message_bytes_max")]
        max_message_bytes: u32,
        /// Largest frame on the control stream; absent, a runner keeps
        /// [`super::CONTROL_MESSAGE_BYTES_MAX`].
        #[serde(default = "control_message_bytes_max")]
        max_control_message_bytes: u32,
    },
    /// A committed operator change pushes policy without inventing a request id.
    Policy {
        /// Current complete heartbeat policy, capability verdict and park releases.
        #[serde(borrow)]
        response: HeartbeatResponse<'a>,
    },
    /// A run assigned under the runner's available capacity.
    Run {
        /// A fleet's turn, with its payload.
        #[serde(borrow)]
        run: TaggedRun<'a>,
    },
    /// Current policy, capability verdict and parked-sandbox releases.
    Heartbeat {
        /// Identifier of the heartbeat request.
        request_id: NonZeroU64,
        /// Existing complete heartbeat response or refusal.
        #[serde(borrow)]
        answer: Answer<'a, HeartbeatResponse<'a>>,
    },
    /// Application responsiveness acknowledgement.
    Pong {
        /// Identifier of the ping request.
        request_id: NonZeroU64,
    },
    /// One complete answer for every entry in the renewal batch.
    Renewed {
        /// Identifier of the renewal batch.
        request_id: NonZeroU64,
        /// Run-specific deadlines, usage acknowledgements or refusals.
        #[serde(borrow)]
        runs: Vec<RenewalAnswer<'a>>,
    },
    /// The report settled, repeated its saved result, or was refused.
    ReportAck {
        /// Identifier of this transmission of the pending report.
        request_id: NonZeroU64,
        /// Run whose pending in-memory report this answer acknowledges.
        #[serde(borrow)]
        run_id: Cow<'a, str>,
        /// Full report response or classified refusal.
        #[serde(borrow)]
        answer: Answer<'a, ReportResponse>,
    },
    /// Pending input assigned under the requesting run's fence.
    Folded {
        /// Identifier of the folds request.
        request_id: NonZeroU64,
        /// Run whose input inbox receives this answer.
        #[serde(borrow)]
        run_id: Cow<'a, str>,
        /// Assigned inputs or classified refusal.
        #[serde(borrow)]
        answer: Answer<'a, FoldResponse<'a>>,
    },
    /// A run's fleet context, or why the run may not read it.
    ContextLoaded {
        /// Identifier of the context-load request.
        request_id: NonZeroU64,
        /// Run whose read this answers.
        #[serde(borrow)]
        run_id: Cow<'a, str>,
        /// The stored context, or a classified refusal.
        #[serde(borrow)]
        answer: Answer<'a, crate::context::ContextLoadResponse>,
    },
    /// A run's context save, stored or refused.
    ContextSaved {
        /// Identifier of the context-save request.
        request_id: NonZeroU64,
        /// Run whose save this answers.
        #[serde(borrow)]
        run_id: Cow<'a, str>,
        /// The stored version, or a classified refusal.
        #[serde(borrow)]
        answer: Answer<'a, crate::context::ContextSaveResponse>,
    },
    /// Exact ordinary checkpoint command result; all correlation fields are echoed.
    TurnCheckpoint {
        /// Transport request identity.
        request_id: NonZeroU64,
        /// Ordinary run that authorized this command.
        #[serde(borrow)]
        run_id: Cow<'a, str>,
        /// Stable identity retained when an acknowledgement is lost.
        operation_id: crate::run::CheckpointOperationId,
        /// Echoed even for refusals, so another operation cannot satisfy this request.
        kind: crate::run::TurnCheckpointKind,
        /// Full response or safe registered refusal.
        #[serde(borrow)]
        answer: Answer<'a, crate::run::TurnCheckpointResponse>,
    },
    /// A foldable message arrived for a live chat run; the runner may fetch folds.
    FoldWaits {
        /// Live run whose inbox has waiting input.
        #[serde(borrow)]
        run_id: Cow<'a, str>,
    },
    /// Stop the named running run.
    Cancel {
        /// Run whose interrupt token must be cancelled.
        #[serde(borrow)]
        run_id: Cow<'a, str>,
        /// Why this run no longer has authority.
        #[serde(borrow)]
        error_code: Cow<'a, str>,
    },
    /// Reconnect after drain, or halt when superseded.
    GoAway {
        /// An absent code denotes ordinary graceful drain.
        #[serde(borrow)]
        error_code: Option<Cow<'a, str>>,
    },
}

impl Down<'_> {
    /// The response follows its request's kind; unsolicited control stays separate.
    #[must_use]
    pub const fn stream_kind(&self) -> StreamKind {
        match self {
            Self::ReportAck { .. } | Self::TurnCheckpoint { .. } => StreamKind::Reports,
            Self::Run { .. }
            | Self::Folded { .. }
            | Self::ContextLoaded { .. }
            | Self::ContextSaved { .. } => StreamKind::Work,
            Self::Welcome { .. }
            | Self::Prepared { .. }
            | Self::Policy { .. }
            | Self::Heartbeat { .. }
            | Self::Pong { .. }
            | Self::Renewed { .. }
            | Self::FoldWaits { .. }
            | Self::Cancel { .. }
            | Self::GoAway { .. } => StreamKind::Control,
        }
    }

    /// Unsolicited assignments, cancellation and drain create no pending request.
    #[must_use]
    pub const fn request_id(&self) -> Option<NonZeroU64> {
        match self {
            Self::Welcome { request_id, .. }
            | Self::Prepared { request_id, .. }
            | Self::Heartbeat { request_id, .. }
            | Self::Pong { request_id }
            | Self::Renewed { request_id, .. }
            | Self::ReportAck { request_id, .. }
            | Self::TurnCheckpoint { request_id, .. }
            | Self::ContextLoaded { request_id, .. }
            | Self::ContextSaved { request_id, .. }
            | Self::Folded { request_id, .. } => Some(*request_id),
            Self::Run { .. }
            | Self::Policy { .. }
            | Self::FoldWaits { .. }
            | Self::Cancel { .. }
            | Self::GoAway { .. } => None,
        }
    }
}

/// The work-stream ceiling a welcome that names none implies.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the frame ceiling is 32 MiB, far below u32::MAX"
)]
const fn message_bytes_max() -> u32 {
    super::MESSAGE_BYTES_MAX as u32
}

/// The control-stream ceiling a welcome that names none implies.
#[expect(
    clippy::cast_possible_truncation,
    reason = "the control ceiling is 2 MiB, far below u32::MAX"
)]
const fn control_message_bytes_max() -> u32 {
    super::CONTROL_MESSAGE_BYTES_MAX as u32
}
