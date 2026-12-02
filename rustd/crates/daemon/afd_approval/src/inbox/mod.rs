//! The operator's side of an approval gate: read the queue and answer one.
//!
//! Nothing expires a gate. A read reports `timed_out` for an unanswered gate
//! past its `expires_at`, and the gate stays answerable.
//!
//! # Two sides of one table, and they are not symmetric
//!
//! The runner plane raises a run's question on the turn it holds. This is the
//! PERSON's side, and the asymmetry is deliberate: a run asks about one turn,
//! where a person browses a queue they did not raise and answers rows they
//! have to be authorised for. Different questions, different scoping, so
//! different types over one table.
//!
//! # The race is decided by Postgres, not by this crate
//!
//! Two operators answering one gate at the same instant both run one UPDATE
//! carrying `WHERE resolved_at IS NULL`. Exactly one updates a row; the other's
//! `RETURNING` comes back empty, which is how [`Resolution`] tells "you decided
//! this" from "somebody already had". A read-then-write would let both believe
//! they won and both tell their person so.
//!
//! # A resolved gate never reopens the turn that waited
//!
//! Nothing here writes back to the waiting turn. It is terminal by design: a
//! resolved gate lands a NEW turn carrying `actor=continuation:<original>`, so
//! the history keeps both the run that asked and the run that followed from
//! the answer. Re-opening the first would erase the fact that a person was
//! ever asked.

mod announce;
mod resolve;
mod row;

use af_core::id::Uuid7;
use afd_api_wire::approval::GateStatus;
use afd_bus::Handle;
use afd_db::Db;
use afd_turns::Turns;
use jiff_sqlx::ToSqlx as _;

pub use self::row::{Cursor, Filter, GateRow, Resolution, Resolved};

use self::row::StoredGate;
use crate::sql;
use crate::{Result, error};

/// The filter that means "every fleet" / "every type".
///
/// An empty string rather than a `NULL`: the statement spells the disabled arm
/// `$3 = ''`, so one binding serves both the filtered and unfiltered read and
/// there is no second statement to keep in step.
pub(super) const NO_FILTER: &str = "";

const CONTEXT_PAGE: &str = "gate.inbox.page";
const CONTEXT_ONE: &str = "gate.inbox.one";

/// The operator's queue over one workspace's gates.
#[derive(Debug, Clone)]
pub struct Inbox {
    database: Db,
    bus: Handle,
    /// Where an answered gate's answer turn is accepted, before anything is
    /// queued. Distinct from [`Self::bus`], which still publishes the
    /// answer frame a watcher sees.
    turns: Turns,
}

impl Inbox {
    /// A queue over `database`, continuing approved runs through
    /// `turns` and announcing them on `queue`.
    #[must_use]
    pub const fn new(database: Db, bus: Handle, turns: Turns) -> Self {
        Self {
            database,
            bus,
            turns,
        }
    }

    /// One page of `workspace`'s gates, newest first.
    ///
    /// An absent `filter.status` reads every state rather than defaulting to
    /// pending, which is why the order flipped: see [`sql::SELECT_GATE_PAGE`].
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub async fn page(
        &self,
        workspace: &Uuid7,
        filter: Filter<'_>,
        cursor: Option<Cursor<'_>>,
        limit: i64,
    ) -> Result<Vec<GateRow>> {
        let mut connection = self.database.acquire().await?;
        let gate_type = filter.gate_type.unwrap_or(NO_FILTER);
        let cursor_at = cursor.map(|at| at.created_at.to_sqlx());
        let cursor_id = cursor.map(|at| at.gate_id);
        let timed_out = GateStatus::TimedOut.as_str();
        let rows = match filter.status {
            None => sqlx::query_as::<_, StoredGate>(sql::SELECT_GATE_PAGE)
                .bind(workspace)
                .bind(filter.fleet_id)
                .bind(gate_type)
                .bind(cursor.is_some())
                .bind(cursor_at)
                .bind(cursor_id)
                .bind(limit)
                .bind(timed_out)
                .fetch_all(&mut *connection)
                .await
                .map_err(error::query(CONTEXT_PAGE))?,
            Some(GateStatus::TimedOut) => {
                sqlx::query_as::<_, StoredGate>(sql::SELECT_GATE_PAGE_TIMED_OUT)
                    .bind(workspace)
                    .bind(filter.fleet_id)
                    .bind(gate_type)
                    .bind(cursor.is_some())
                    .bind(cursor_at)
                    .bind(cursor_id)
                    .bind(limit)
                    .bind(timed_out)
                    .fetch_all(&mut *connection)
                    .await
                    .map_err(error::query(CONTEXT_PAGE))?
            }
            Some(status) => sqlx::query_as::<_, StoredGate>(sql::SELECT_GATE_PAGE_BY_STATUS)
                .bind(workspace)
                .bind(status.as_str())
                .bind(filter.fleet_id)
                .bind(gate_type)
                .bind(cursor.is_some())
                .bind(cursor_at)
                .bind(cursor_id)
                .bind(limit)
                .bind(timed_out)
                .fetch_all(&mut *connection)
                .await
                .map_err(error::query(CONTEXT_PAGE))?,
        };

        Ok(rows.into_iter().map(GateRow::from).collect())
    }

    /// One gate by id, inside `workspace`.
    ///
    /// `Ok(None)` covers both "no such gate" and "that gate is another
    /// workspace's" — the scope is an authorization, so the two must be
    /// indistinguishable to a caller probing identifiers.
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub async fn one(&self, workspace: &Uuid7, gate: &Uuid7) -> Result<Option<GateRow>> {
        let mut connection = self.database.acquire().await?;
        let row = sqlx::query_as::<_, StoredGate>(sql::SELECT_GATE_BY_ID)
            .bind(gate)
            .bind(workspace)
            .bind(GateStatus::TimedOut.as_str())
            .fetch_optional(&mut *connection)
            .await
            .map_err(error::query(CONTEXT_ONE))?;

        Ok(row.map(GateRow::from))
    }
}
