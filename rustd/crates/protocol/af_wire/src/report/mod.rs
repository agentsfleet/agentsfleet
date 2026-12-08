//! Run renewal and the terminal execution report — the metering-bearing half.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::tool_trace::RawToolTrace;
#[cfg(feature = "openapi")]
use crate::tool_trace::ToolTrace;

/// Final run outcome reported by the runner. Server-only statuses are excluded.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// The run finished and produced a result.
    Processed,
    /// The run failed.
    FleetError,
    /// A person stopped the run's turn, and the runner ended the run early.
    ///
    /// Reported only after the daemon said so: a `Down::Cancel` naming
    /// `UZ-RUN-022`, or a renewal refused with it. Usage is billed and the
    /// run's items stay, but the turns it served get no answer.
    Stopped,
    /// The run asked the person a question and ended to wait for the answer.
    ///
    /// `response_text` carries the question. The runner saved a checkpoint at
    /// the asking call, and the answer resumes the run from it.
    Waiting,
    /// The run armed a durable timer and yielded the turn to sleep until it
    /// fires.
    ///
    /// The daemon releases the thread and runner slot immediately; the runner
    /// may park its warm sandbox while waiting for the follow-up turn.
    Sleeping,
}

impl Outcome {
    /// The verdict as it is spelled on the wire and in a stored row.
    ///
    /// The same bytes `serde` writes — the `rename_all` above and this must
    /// agree, because a product event groups runs by this string while the
    /// event row stores the serialized one, and a dashboard joining the two
    /// would silently find nothing if they drifted.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Processed => "processed",
            Self::FleetError => "fleet_error",
            Self::Stopped => "stopped",
            Self::Waiting => "waiting",
            Self::Sleeping => "sleeping",
        }
    }
}

/// Why a run failed, at the granularity the classification site knows.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FailureClass {
    /// The sandbox could not be established to the assigned posture.
    StartupPosture,
    /// Policy refused an action the run attempted.
    PolicyDeny,
    /// The run exceeded its wall-clock deadline and was killed.
    TimeoutKill,
    /// The run exceeded its memory ceiling and was killed.
    OomKill,
    /// The run exceeded another resource ceiling and was killed.
    ResourceKill,
    /// The runner process itself failed.
    RunnerCrash,
    /// The connection to the child was lost.
    TransportLoss,
    /// The run expired before the run finished.
    RunExpired,
    /// Renewal was refused and the child was terminated.
    RenewalTerminate,
    /// The run would not fit the runner protocol's frame
    /// (`crate::protocol::MESSAGE_BYTES_MAX`). Set by `agentsfleetd`, never a
    /// runner: the run is failed at assignment and never sent.
    FrameTooLarge,
}

/// One run's native renewal acknowledgement.
///
/// The authoritative new kill deadline. A non-`200` means stop renewing and kill
/// the child — the run is over.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RenewResponse {
    /// The new deadline.
    #[serde(with = "crate::instant")]
    pub run_expires_at: jiff::Timestamp,
    /// Highest usage record saved. Discard records through this number and resend later ones.
    /// An unreadable body saves no records, even when renewal succeeds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recorded_through: Option<u32>,
}

/// Usage since the last confirmed renewal, one record per provider request. Repeating records
/// does not add charges. The server measures runtime separately.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default, garde::Validate)]
#[serde(deny_unknown_fields)]
pub struct RenewRequest {
    /// One line per provider request, possibly none.
    #[garde(dive)]
    pub requests: crate::usage::RequestLines,
}

/// Latency the runner observed for one run.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportTelemetry {
    /// Milliseconds from the start of the run to its first answer chunk, or
    /// `0` when it sent none.
    ///
    /// The run starts once memory and the sandbox are ready, so setup
    /// is not counted here; `wall_ms` counts it.
    pub time_to_first_token_ms: u32,
    /// Total wall-clock milliseconds.
    pub wall_ms: u64,
    /// Where the run's time went, segment by segment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub segments: Option<RunSegments>,
}

/// The runner's own segments of one run, in milliseconds on its clock.
///
/// Not a partition of the run: the sandbox wait runs beside the model's
/// time. A segment the run never reached is absent, never zero.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunSegments {
    /// The memory read, when the run carried no window.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_ms: Option<u64>,
    /// The model's turns, and nothing the run spent on its saves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_ms: Option<u64>,
    /// The run's waits on its saves: a boundary's pause, a question's save
    /// and the end's wait for the last publication.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checkpoint_ms: Option<u64>,
    /// The tools those turns called.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools_ms: Option<u64>,
    /// How long the turn's sandbox calls waited on the build.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_wait_ms: Option<u64>,
    /// Park-or-destroy up to the start of the report post.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settle_ms: Option<u64>,
}

/// Session cursor echoed on a terminal report.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportCheckpoint<'a> {
    /// The last event this session processed.
    #[serde(borrow)]
    pub last_turn_id: Cow<'a, str>,
}

/// Native runner report — one batched write keyed by event id.
//
// The fencing token is echoed and verified: a holder a reassignment superseded, carrying a token
// below the fleet's live sequence is refused. No runner id — the token owns the
// identity.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportRequest<'a> {
    /// The run being reported on.
    #[serde(borrow)]
    pub run_id: Cow<'a, str>,
    /// The event this report is about.
    #[serde(borrow)]
    pub turn_id: Cow<'a, str>,
    /// Monotonic guard, verified against the fleet's live sequence.
    pub fencing_token: u64,
    /// The binary verdict.
    pub outcome: Outcome,
    /// Safe-boundary task disposition, independently verified before changing task state.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub durable_task: Option<crate::durable_task::DurableTaskReport>,
    /// The granular cause when the run failed.
    pub failure_reason: Option<FailureClass>,
    /// Human-readable cause, stored only on failure.
    #[serde(borrow)]
    pub failure_detail: Cow<'a, str>,
    /// The run's output, or its question when the outcome is `waiting`.
    #[serde(borrow)]
    pub response_text: Cow<'a, str>,
    /// The run's total tokens, for the event history. Billing charges
    /// `requests`, never this sum.
    pub tokens: u64,
    /// The provider requests no renewal acknowledged yet, one line each.
    pub requests: crate::usage::RequestLines,
    /// Latency the runner observed.
    pub telemetry: ReportTelemetry,
    /// Where to resume this session.
    #[serde(borrow)]
    pub checkpoint: ReportCheckpoint<'a>,
    /// Every tool call the run made, kept with its answer. Absent from
    /// runners that do not record one. A trace that is not one, or that
    /// breaks a bound, is dropped and the report still settles.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<ToolTrace<'static>>))]
    pub tool_calls: Option<RawToolTrace<'a>>,
    /// Until when this runner keeps the run's sandbox parked, frozen, for the
    /// fleet's next event. Absent when it parks none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        with = "crate::instant::option"
    )]
    pub parked_until: Option<jiff::Timestamp>,
    /// The last folded message a completed model call read, by sequence:
    /// every message the run was assigned up to it settles with this report's
    /// answer. Absent when the run folded nothing, and ignored unless the run
    /// succeeded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folded_through_sequence: Option<i64>,
    /// What the run learned, for the fleet's next run. Written before the
    /// report settles, so the next run's memory window holds it. Entries
    /// past 262144 bytes in total are dropped and counted, never refused.
    #[serde(borrow, default, skip_serializing_if = "Vec::is_empty")]
    pub memory: Vec<crate::memory::MemoryDelta<'a>>,
}

/// The exact local park the daemon accepted with a terminal report.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AcceptedPark {
    /// Run that parked the sandbox; a later run's park is independent.
    pub run_id: String,
    /// Thread fence under which this park was accepted.
    pub fencing_token: u64,
    /// Deadline saved by the daemon, capped by its idle policy.
    #[serde(with = "crate::instant")]
    pub expires_at: jiff::Timestamp,
}

/// Native report acknowledgement payload.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportResponse {
    /// Whether the write landed.
    pub ok: bool,
    /// Accepted retained sandbox, or none when expired, consumed or refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub park: Option<AcceptedPark>,
}

#[cfg(test)]
mod tests;
