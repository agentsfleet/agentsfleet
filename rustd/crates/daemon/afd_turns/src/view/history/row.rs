//! One row of history, as an operator sees it.
//!
//! # Decoded by name, then mapped
//!
//! [`Stored`] is the row as the table spells it — `token_count`,
//! `failure_reason` — decoded by `sqlx::FromRow`, which binds by COLUMN NAME,
//! so a `SELECT` list edited into another order cannot swap two same-typed
//! columns the way a positional decoder could. [`TurnRow`] is the row as the
//! wire spells it (`af_wire::turn::TurnSummary`), and the one `From` between
//! them is the only place the two vocabularies meet.

use af_core::id::Uuid7;
use std::borrow::Cow;

use af_wire::turn::TurnSummary;
use jiff::Timestamp;
use sqlx::FromRow as _;
use sqlx::postgres::PgRow;

use crate::view::error::{Error, row_malformed};

/// What a refused row decode is reported as: the row, not one column, since
/// `sqlx` names the column in the cause it carries.
const ROW: &str = "event row";

/// One event, with everything the console renders about it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TurnRow {
    /// The fleet this event belongs to.
    pub fleet_id: Uuid7,
    /// The canonical event identifier.
    pub turn_id: Uuid7,
    /// The workspace the fleet belongs to.
    pub workspace_id: Uuid7,
    /// Who or what produced the event.
    pub actor: String,
    /// How the event entered the system, as stored.
    pub event_type: String,
    /// Where the event's run got to, as stored.
    pub status: String,
    /// Tokens the run spent, absent until a runner reports.
    pub tokens: Option<i64>,
    /// Wall milliseconds the run took, absent until a runner reports. A span,
    /// so it stays a count.
    pub wall_ms: Option<i64>,
    /// What refused or failed the run, absent on a clean one.
    pub failure_label: Option<String>,
    /// The operator-readable cause line, absent when none was carried.
    pub failure_detail: Option<String>,
    /// The preference replaced by the model default on this turn.
    pub effort_fallback: Option<af_wire::reasoning::EffortFallback>,
    /// The event this one continues, set on a continuation.
    pub resumes_turn_id: Option<Uuid7>,
    /// When the row was created.
    pub created_at: Timestamp,
    /// When the row last changed.
    pub updated_at: Timestamp,
    /// Summed `charged_nanos` over this event's charge rows.
    ///
    /// `None` when the event recorded no charge. That is rendered as UNKNOWN
    /// and never as a zero charge — an unbilled run and a free run are
    /// different facts. Cost is server truth.
    pub cost_nanos: Option<i64>,
    /// Durable task this turn ran for, absent on ordinary chat turns.
    pub durable_task_id: Option<Uuid7>,
    /// Title of the durable task this turn ran for, absent on ordinary chat turns.
    pub durable_task_title: Option<String>,
}

/// The row as the history reads spell a `thread.turns` event.
#[derive(sqlx::FromRow)]
pub(crate) struct Stored {
    fleet_id: Uuid7,
    turn_id: Uuid7,
    workspace_id: Uuid7,
    actor: String,
    event_type: String,
    status: String,
    token_count: Option<i64>,
    wall_ms: Option<i64>,
    failure_reason: Option<String>,
    failure_detail: Option<String>,
    effort_fallback: Option<sqlx::types::Json<af_wire::reasoning::EffortFallback>>,
    resumes_turn_id: Option<Uuid7>,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    created_at: Timestamp,
    #[sqlx(try_from = "jiff_sqlx::Timestamp")]
    updated_at: Timestamp,
    cost_nanos: Option<i64>,
    durable_task_id: Option<Uuid7>,
    durable_task_title: Option<String>,
}

impl From<Stored> for TurnRow {
    fn from(stored: Stored) -> Self {
        Self {
            fleet_id: stored.fleet_id,
            turn_id: stored.turn_id,
            workspace_id: stored.workspace_id,
            actor: stored.actor,
            event_type: stored.event_type,
            status: stored.status,
            tokens: stored.token_count,
            wall_ms: stored.wall_ms,
            failure_label: stored.failure_reason,
            failure_detail: stored.failure_detail,
            effort_fallback: stored.effort_fallback.map(|value| value.0),
            resumes_turn_id: stored.resumes_turn_id,
            created_at: stored.created_at,
            updated_at: stored.updated_at,
            cost_nanos: stored.cost_nanos,
            durable_task_id: stored.durable_task_id,
            durable_task_title: stored.durable_task_title,
        }
    }
}

impl TurnRow {
    /// Decode one row by column name.
    ///
    /// # Errors
    /// [`Error::RowMalformed`] when a column is missing or not the type this
    /// build reads — a schema this binary was not built for, not a caller's
    /// mistake.
    pub(crate) fn read(row: &PgRow) -> Result<Self, Error> {
        Stored::from_row(row)
            .map(Self::from)
            .map_err(row_malformed(ROW))
    }

    /// This row as the wire serves it — the listing's shape, borrowed.
    ///
    /// One mapping for the two surfaces that emit a row: the events listing
    /// and the live tail's completion frame. Declared on the row rather than
    /// beside either emitter, so a column added here cannot reach one and not
    /// the other.
    #[must_use]
    pub fn summary(&self) -> TurnSummary<'_> {
        TurnSummary {
            fleet_id: Cow::Borrowed(self.fleet_id.as_str()),
            turn_id: Cow::Borrowed(self.turn_id.as_str()),
            workspace_id: Cow::Borrowed(self.workspace_id.as_str()),
            actor: Cow::Borrowed(&self.actor),
            event_type: Cow::Borrowed(&self.event_type),
            status: Cow::Borrowed(&self.status),
            tokens: self.tokens,
            wall_ms: self.wall_ms,
            failure_label: self.failure_label.as_deref().map(Cow::Borrowed),
            effort_fallback: self.effort_fallback,
            failure_detail: self.failure_detail.as_deref().map(Cow::Borrowed),
            resumes_turn_id: self
                .resumes_turn_id
                .as_ref()
                .map(|id| Cow::Borrowed(id.as_str())),
            created_at: self.created_at,
            updated_at: self.updated_at,
            cost_nanos: self.cost_nanos,
            durable_task_id: self
                .durable_task_id
                .as_ref()
                .map(|id| Cow::Borrowed(id.as_str())),
            durable_task_title: self.durable_task_title.as_deref().map(Cow::Borrowed),
        }
    }
}
