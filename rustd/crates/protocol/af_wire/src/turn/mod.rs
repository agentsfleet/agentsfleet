//! The normalized turn every producer emits and every consumer reads.

use std::borrow::Cow;

use serde::{Deserialize, Serialize};

use crate::tool_trace::RawToolTrace;
#[cfg(feature = "openapi")]
use crate::tool_trace::ToolTrace;

/// How a turn entered the system.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TurnKind {
    /// An operator or user message.
    Chat,
    /// An inbound webhook from a connected integration.
    Webhook,
    /// A scheduled trigger.
    Cron,
    /// A re-enqueue continuing an earlier run.
    Continuation,
    /// An asynchronous cross-lane subagent prompt, reply, escalation, or peer message.
    SubagentMsg,
}

/// The stored spellings, declared once (RULE UFS).
///
/// `parse` and [`TurnKind::as_str`] are inverses, so each word appeared twice
/// — and a pair that drifted would make a type this daemon writes one it cannot
/// read back. Naming them here leaves one edit site per spelling and keeps the
/// two matches beside each other, which is what makes a missing variant a build
/// failure in the file where its reader lives.
const CHAT: &str = "chat";
const WEBHOOK: &str = "webhook";
const CRON: &str = "cron";
const CONTINUATION: &str = "continuation";
const SUBAGENT_MSG: &str = "subagent_msg";

impl TurnKind {
    /// The type `stored` names, or nothing when it names none.
    ///
    /// The set is CLOSED, and an unrecognised spelling answers `None` rather
    /// than a default. A producer from a newer build can write a type this
    /// daemon has no execution path for; running it as `chat` would execute
    /// the wrong thing, and the caller can end the delivery instead.
    #[must_use]
    pub fn parse(stored: &str) -> Option<Self> {
        match stored {
            CHAT => Some(Self::Chat),
            WEBHOOK => Some(Self::Webhook),
            CRON => Some(Self::Cron),
            CONTINUATION => Some(Self::Continuation),
            SUBAGENT_MSG => Some(Self::SubagentMsg),
            _unknown => None,
        }
    }

    /// The word a stored row or the wire spells this type as.
    ///
    /// The inverse of [`Self::parse`], and deliberately a `match` beside it
    /// rather than a serde round trip: the two are read together, so a variant
    /// added without a spelling fails the build in the same file where its
    /// reader lives.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Chat => CHAT,
            Self::Webhook => WEBHOOK,
            Self::Cron => CRON,
            Self::Continuation => CONTINUATION,
            Self::SubagentMsg => SUBAGENT_MSG,
        }
    }
}

mod answer;
mod entry;
mod message;
mod steer;

pub use self::answer::QuestionAnswer;

pub use self::message::{MESSAGE, message_of};

/// One uploaded file attached to a turn, as returned by turn and thread reads.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnUpload {
    /// Minted upload identifier.
    pub id: String,
    /// Original file name as sent by the caller; omitted when unnamed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Server-verified media type (RFC 9110).
    pub media_type: String,
    /// Exact byte length of the stored file.
    pub size_bytes: u64,
}

/// Upload identifiers referenced by a stored chat request in the turn ledger.
#[must_use]
pub fn uploads_of(request_json: &str) -> Vec<String> {
    #[derive(Deserialize)]
    struct StoredUploads {
        #[serde(default)]
        uploads: Vec<String>,
    }
    serde_json::from_str::<StoredUploads>(request_json).map_or_default(|req| req.uploads)
}

/// Whether a stored chat request carries upload identifiers.
#[must_use]
pub fn has_uploads(request_json: &str) -> bool {
    !uploads_of(request_json).is_empty()
}

pub use self::entry::Entry;

pub use self::steer::{
    FleetSteerBody, OPERATION_ID_MAX_BYTES, SteerAccepted, SteerDisposition, SteerRequest,
    sender_line,
};
#[cfg(feature = "openapi")]
pub use self::steer::{SteerMultipart, SteerMultipartRequest};

/// A turn and its original request body. The runner reads `request_json`; API responses
/// return it unchanged.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TurnEnvelope<'a> {
    /// The canonical turn identifier, the same on every surface that shows
    /// the turn.
    #[serde(borrow)]
    pub turn_id: Cow<'a, str>,
    /// The fleet this turn belongs to.
    #[serde(borrow)]
    pub fleet_id: Cow<'a, str>,
    /// The workspace the fleet belongs to.
    #[serde(borrow)]
    pub workspace_id: Cow<'a, str>,
    /// Who or what produced the turn.
    #[serde(borrow)]
    pub actor: Cow<'a, str>,
    /// How the turn entered the system.
    pub event_type: TurnKind,
    /// Original request body, returned unchanged.
    #[serde(borrow)]
    pub request_json: Cow<'a, str>,
    /// When the turn was created.
    #[serde(with = "crate::instant")]
    pub created_at: jiff::Timestamp,
}

/// One turn as the operator surface renders it.
//
// Field order is load-bearing. `serde_json` emits the struct's field set in
// DECLARATION order, and the tenant shape suite pins key set AND order — a
// reordering that a set comparison would call identical is one a client reading
// ordered columns can feel.
//
// Every optional stays on the wire as an explicit `null` rather than being
// skipped, which is this crate's rule everywhere and the reason it declares no
// `skip_serializing_if`: a client already parsing `null` for an absent optional
// would see a dropped key as a byte mismatch.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnSummary<'a> {
    /// The fleet this turn belongs to.
    #[serde(borrow)]
    pub fleet_id: Cow<'a, str>,
    /// The canonical turn identifier — the stream entry id that produced it.
    #[serde(borrow)]
    pub turn_id: Cow<'a, str>,
    /// The workspace the fleet belongs to.
    #[serde(borrow)]
    pub workspace_id: Cow<'a, str>,
    /// Who or what produced the turn.
    #[serde(borrow)]
    pub actor: Cow<'a, str>,
    /// How the turn entered the system, as stored.
    #[serde(borrow)]
    pub event_type: Cow<'a, str>,
    /// Where the turn's run got to, as stored.
    #[serde(borrow)]
    pub status: Cow<'a, str>,
    /// Tokens the run spent, absent until a runner reports.
    pub tokens: Option<i64>,
    /// Wall milliseconds the run took, absent until a runner reports.
    pub wall_ms: Option<i64>,
    /// What refused or failed the run, absent on a clean one.
    #[serde(borrow)]
    pub failure_label: Option<Cow<'a, str>>,
    /// The operator-readable cause line, absent when none was carried.
    #[serde(borrow)]
    pub failure_detail: Option<Cow<'a, str>>,
    /// Present when this turn uses the model default for an unavailable effort.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_fallback: Option<crate::reasoning::EffortFallback>,
    /// The turn this one continues, set on a continuation.
    #[serde(borrow)]
    pub resumes_turn_id: Option<Cow<'a, str>>,
    /// When the row was created.
    #[serde(with = "crate::instant")]
    pub created_at: jiff::Timestamp,
    /// When the row last changed.
    #[serde(with = "crate::instant")]
    pub updated_at: jiff::Timestamp,
    /// What this turn actually cost, summed over its telemetry rows.
    //
    // `null` when the event recorded no telemetry, which the console renders
    // as UNKNOWN and never as a zero charge — an unbilled run and a free run
    // are different facts. Cost is server truth: a client must not derive it
    // from `tokens`.
    #[serde(with = "crate::nanos::option")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<crate::nanos::Decimal>))]
    pub cost_nanos: Option<i64>,
    /// Durable task this turn ran for, absent on ordinary chat turns.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub durable_task_id: Option<Cow<'a, str>>,
    /// Title of the durable task this turn ran for, absent on ordinary chat turns.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub durable_task_title: Option<Cow<'a, str>>,
}

/// A page of turn history.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnsResponse<'a> {
    /// The turns on this page, newest first.
    pub items: Vec<TurnSummary<'a>>,
    /// Where the next page resumes, or `null` on the last one.
    #[serde(borrow)]
    pub next_cursor: Option<Cow<'a, str>>,
}

/// One turn as the expanded view renders it — bodies included.
// Separate from [`TurnSummary`] because list reads skip bodies; field order is
// pinned by the wire shape suite, and `request_json` stays a JSON string.
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TurnDetail<'a> {
    /// The fleet this turn belongs to.
    #[serde(borrow)]
    pub fleet_id: Cow<'a, str>,
    /// The canonical turn identifier — the stream entry id that produced it.
    #[serde(borrow)]
    pub turn_id: Cow<'a, str>,
    /// The workspace the fleet belongs to.
    #[serde(borrow)]
    pub workspace_id: Cow<'a, str>,
    /// Who or what produced the turn.
    #[serde(borrow)]
    pub actor: Cow<'a, str>,
    /// How the turn entered the system, as stored.
    #[serde(borrow)]
    pub event_type: Cow<'a, str>,
    /// Where the turn's run got to, as stored.
    #[serde(borrow)]
    pub status: Cow<'a, str>,
    /// The trigger payload as stored, serialized to text.
    #[serde(borrow)]
    pub request_json: Cow<'a, str>,
    /// The agent's full answer.
    ///
    /// `null` while a run is in flight, and on a run that failed before
    /// producing one.
    #[serde(borrow)]
    pub response_text: Option<Cow<'a, str>>,
    /// Recorded tool calls, including arguments and outcomes. Null means records are
    /// unavailable, not that no tools ran.
    #[serde(borrow)]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<ToolTrace<'static>>))]
    pub tool_calls: Option<RawToolTrace<'a>>,
    /// Retained public task progress, separate from private conversation state.
    #[serde(default)]
    pub durable_task_activity: crate::activity::DurableTaskActivityHistory,
    /// Tokens the run spent, absent until a runner reports.
    pub tokens: Option<i64>,
    /// Wall milliseconds the run took, absent until a runner reports.
    pub wall_ms: Option<i64>,
    /// What refused or failed the run, absent on a clean one.
    #[serde(borrow)]
    pub failure_label: Option<Cow<'a, str>>,
    /// The operator-readable cause line, absent when none was carried.
    #[serde(borrow)]
    pub failure_detail: Option<Cow<'a, str>>,
    /// Present when this turn uses the model default for an unavailable effort.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort_fallback: Option<crate::reasoning::EffortFallback>,
    /// The turn this one continues, set on a continuation.
    #[serde(borrow)]
    pub resumes_turn_id: Option<Cow<'a, str>>,
    /// The earliest continuation turn that resumed this turn; populated on
    /// single-turn detail reads and omitted on thread pages or when none exists.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub continued_by_turn_id: Option<Cow<'a, str>>,
    /// When the row was created.
    #[serde(with = "crate::instant")]
    pub created_at: jiff::Timestamp,
    /// When the row last changed.
    #[serde(with = "crate::instant")]
    pub updated_at: jiff::Timestamp,
    /// What this turn actually cost, summed over its telemetry rows.
    //
    // `null` when the event recorded no telemetry — see [`TurnSummary`] on
    // why that is never rendered as a zero charge.
    #[serde(with = "crate::nanos::option")]
    #[cfg_attr(feature = "openapi", schema(value_type = Option<crate::nanos::Decimal>))]
    pub cost_nanos: Option<i64>,
    /// Durable task this turn ran for, absent on ordinary chat turns.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub durable_task_id: Option<Cow<'a, str>>,
    /// Title of the durable task this turn ran for, absent on ordinary chat turns.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub durable_task_title: Option<Cow<'a, str>>,
    /// Files uploaded with this turn, in part order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub uploads: Vec<TurnUpload>,
    /// Immutable versions referenced in this answer.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<crate::artifact::Artifact>,
}

/// A page of one fleet's chat thread, bodies included (`total` stays `null`).
#[cfg_attr(feature = "openapi", derive(utoipa::ToSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThreadResponse<'a> {
    /// The turns on this page, newest first.
    pub items: Vec<TurnDetail<'a>>,
    /// How many turns the thread holds in total. Never populated.
    pub total: Option<u32>,
    /// Where the next page resumes, or `null` when this one ends the walk.
    #[serde(borrow)]
    pub next_cursor: Option<Cow<'a, str>>,
}

#[cfg(test)]
mod tests;
