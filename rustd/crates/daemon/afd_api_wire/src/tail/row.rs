//! Terminal turn row carried inside `TailFrame::TurnComplete`.

use std::borrow::Cow;

use serde::Serialize;

use af_wire::turn::TurnSummary;

/// The terminal row as a completion carries it: [`TurnSummary`] without the
/// two scope columns the channel already names.
///
/// Field for field the listing's shape and order past those two, so the
/// client folds a completion with the decoder it uses for a backfilled page.
/// Built only from a summary, so the one row-to-wire mapping stays the
/// summary's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TailRow<'a> {
    /// The canonical turn identifier.
    pub turn_id: Cow<'a, str>,
    /// Who or what produced the turn.
    pub actor: Cow<'a, str>,
    /// How the turn entered the system, as stored.
    pub event_type: Cow<'a, str>,
    /// Where the turn's run got to, as stored.
    pub status: Cow<'a, str>,
    /// Tokens the run spent, absent until a runner reports.
    pub tokens: Option<i64>,
    /// Wall milliseconds the run took, absent until a runner reports.
    pub wall_ms: Option<i64>,
    /// What refused or failed the run, absent on a clean one.
    pub failure_label: Option<Cow<'a, str>>,
    /// The operator-readable cause line, absent when none was carried.
    pub failure_detail: Option<Cow<'a, str>>,
    /// Which unavailable preference was replaced for this turn.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort_fallback: Option<af_wire::reasoning::EffortFallback>,
    /// The turn this one continues, set on a continuation.
    pub resumes_turn_id: Option<Cow<'a, str>>,
    /// When the row was created.
    #[serde(with = "af_wire::instant")]
    pub created_at: jiff::Timestamp,
    /// When the row last changed.
    #[serde(with = "af_wire::instant")]
    pub updated_at: jiff::Timestamp,
    /// What this turn actually cost, summed over its telemetry rows.
    #[serde(with = "af_wire::nanos::option")]
    pub cost_nanos: Option<i64>,
    /// Durable task this turn ran for, absent on ordinary chat turns.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub durable_task_id: Option<Cow<'a, str>>,
    /// Title of the durable task this turn ran for, absent on ordinary chat turns.
    #[serde(borrow, default, skip_serializing_if = "Option::is_none")]
    pub durable_task_title: Option<Cow<'a, str>>,
}

impl<'a> From<TurnSummary<'a>> for TailRow<'a> {
    fn from(row: TurnSummary<'a>) -> Self {
        let TurnSummary {
            turn_id,
            actor,
            event_type,
            status,
            tokens,
            wall_ms,
            failure_label,
            failure_detail,
            effort_fallback,
            resumes_turn_id,
            created_at,
            updated_at,
            cost_nanos,
            durable_task_id,
            durable_task_title,
            ..
        } = row;
        Self {
            turn_id,
            actor,
            event_type,
            status,
            tokens,
            wall_ms,
            failure_label,
            failure_detail,
            effort_fallback,
            resumes_turn_id,
            created_at,
            updated_at,
            cost_nanos,
            durable_task_id,
            durable_task_title,
        }
    }
}
