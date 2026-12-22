//! Names what `admit_one.sql` decided, in refusal order, without a datastore.
//!
//! The statement returns facts and never a verdict, so the order below is one
//! typed function a unit test reads, and the SQL holds no outcome spellings.

use af_core::id::Uuid7;
use afd_state::FleetStatus;

use crate::Repeated;
use crate::admit::{CancelledTimers, ClosedQuestions, Ledger};
use crate::error::{ErrorKind, Result, query};

/// Context a malformed answer row carries.
const CONTEXT: &str = "read the turn answer";

/// The statement's one answer row.
#[derive(Debug, sqlx::FromRow)]
pub(crate) struct Answer {
    /// Whether a fleet with the id belongs to the caller's workspace.
    pub(crate) fleet_found: bool,
    /// The fleet's stored status, when found.
    pub(crate) status: Option<String>,
    /// Whether every upload id named by `request_json->'uploads'` is stored on this fleet.
    pub(crate) uploads_valid: bool,
    /// Whether this statement wrote the stored row.
    pub(crate) inserted: bool,
    /// The stored row: this statement's, or the one the key already held.
    pub(crate) id: Option<Uuid7>,
    pub(crate) digest: Option<String>,
    pub(crate) fleet: Option<Uuid7>,
    pub(crate) created_at: Option<jiff_sqlx::Timestamp>,
    pub(crate) cancelled_any_count: i64,
    pub(crate) cancelled_sender_count: i64,
    /// Questions this message closed, and the turn that asked each.
    pub(crate) closed_gates: Vec<Uuid7>,
    pub(crate) closed_gate_turns: Vec<Uuid7>,
    /// The fleet's approvals still open after them.
    pub(crate) pending_approvals: i64,
}

/// What the caller bound: the status a runnable turn needs, and the
/// deployment ceiling it was checked against.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Bound {
    pub(crate) runnable: Option<FleetStatus>,
    pub(crate) ceiling_open: bool,
    pub(crate) limit: u64,
}

impl Answer {
    /// The stored row, when the answer carries one.
    fn stored(&self) -> Option<Repeated> {
        Some(Repeated {
            id: self.id.clone()?,
            digest: self.digest.clone()?,
            fleet: self.fleet.clone()?,
            created_at: self.created_at?.to_jiff(),
        })
    }

    /// The fleet's status, refusing a spelling this build does not know.
    fn fleet_status(&self) -> Result<FleetStatus> {
        self.status
            .as_deref()
            .and_then(FleetStatus::parse)
            .ok_or_else(|| {
                query(CONTEXT)(sqlx::Error::ColumnDecode {
                    index: "status".to_owned(),
                    source: "a fleet status this build does not know".into(),
                })
            })
    }
}

/// The outcome, in order: fleet absent, repeat, not runnable, deployment
/// ceiling, accepted.
///
/// # Errors
/// The refusal that applied first, or an unreadable answer: a status this
/// build cannot parse, or open gates that wrote no row.
pub(crate) fn decide(answer: &Answer, bound: Bound) -> Result<Ledger> {
    if !answer.fleet_found {
        return Err(ErrorKind::FleetAbsent.into());
    }
    let stored = answer.stored();
    if let Some(stored) = stored.clone()
        && !answer.inserted
    {
        return Ok(Ledger {
            stored,
            inserted: false,
            cancelled_timers: CancelledTimers::default(),
            closed_questions: ClosedQuestions::default(),
        });
    }
    if let Some(required) = bound.runnable {
        let status = answer.fleet_status()?;
        if status != required {
            return Err(ErrorKind::NotRunnable { status }.into());
        }
    }
    if !answer.uploads_valid {
        return Err(ErrorKind::InvalidUpload.into());
    }
    if !bound.ceiling_open {
        return Err(ErrorKind::OverBudget { limit: bound.limit }.into());
    }
    stored
        .map(|stored| Ledger {
            stored,
            inserted: true,
            cancelled_timers: CancelledTimers::from_counts(
                answer.cancelled_any_count,
                answer.cancelled_sender_count,
            ),
            closed_questions: ClosedQuestions {
                gates: answer
                    .closed_gates
                    .iter()
                    .cloned()
                    .zip(answer.closed_gate_turns.iter().cloned())
                    .collect(),
                pending_approvals: answer.pending_approvals,
            },
        })
        .ok_or_else(|| query(CONTEXT)(sqlx::Error::RowNotFound))
}

#[cfg(test)]
mod tests;
