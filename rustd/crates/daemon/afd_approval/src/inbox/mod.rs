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

/// The filter that means "every status" / "every type".
///
/// An empty string rather than a `NULL`: the statement spells the disabled arms
/// `$2 = ''` and `$4 = ''`, so one binding serves both the filtered and
/// unfiltered read and there is no second statement to keep in step.
pub(super) const NO_FILTER: &str = "";

const CONTEXT_PAGE: &str = "gate.inbox.page";
const CONTEXT_ONE: &str = "gate.inbox.one";
const CONTEXT_SWEEP: &str = "gate.inbox.sweep_expired";
const CONTEXT_NEXT_EXPIRY: &str = "gate.inbox.next_expiring_gate";
const SWEEP_BATCH_LIMIT: i64 = 64;
const SWEEP_RESOLVER: &str = "system:approval_sweep";
const SWEEP_DETAIL: &str = "approval gate expired";
const SWEEP_ANSWER_TEXT: &str = "Approval request timed out without a response.";

#[derive(sqlx::FromRow)]
struct SweptGate {
    gate_id: Uuid7,
    workspace_id: Uuid7,
    fleet_id: Uuid7,
    turn_id: Option<Uuid7>,
    action_id: Uuid7,
    pending_approvals: i64,
}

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
        // `timed_out` is never stored: it is a pending gate past its deadline, so
        // that filter asks for the stored word and for the overdue rows among it.
        let (status, overdue) = match filter.status {
            None => (NO_FILTER, false),
            Some(GateStatus::TimedOut) => (GateStatus::Pending.as_str(), true),
            Some(status) => (status.as_str(), false),
        };
        let rows = sqlx::query_as::<_, StoredGate>(sql::SELECT_GATE_PAGE)
            // Planned with its values on every call. A cached statement settles on one plan
            // for every filter once an early page is costly, and that plan reads the
            // workspace's whole history for each page.
            .persistent(false)
            .bind(workspace)
            .bind(status)
            .bind(filter.fleet_id)
            .bind(filter.gate_type.unwrap_or(NO_FILTER))
            .bind(cursor.is_some())
            // NULL, not a stand-in instant or `''`, when there is no cursor:
            // the statement casts both to their column types so the keyset seek
            // can ride the index, and the `$5 = false` arm is what excludes them.
            .bind(cursor.map(|at| at.created_at.to_sqlx()))
            .bind(cursor.map(|at| at.gate_id))
            .bind(limit)
            .bind(GateStatus::TimedOut.as_str())
            .bind(overdue)
            .fetch_all(&mut *connection)
            .await
            .map_err(error::query(CONTEXT_PAGE))?;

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

    /// Transitions a bounded batch of overdue unanswered approval gates to `timed_out`
    /// with `resolved_at` stamped so expired cards stop blocking grant requests (`M266_001` §4).
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub async fn sweep_expired(&self) -> Result<usize> {
        let mut connection = self.database.acquire().await?;
        let swept: Vec<SweptGate> = sqlx::query_as(sql::SWEEP_EXPIRED_GATES)
            .bind(SWEEP_BATCH_LIMIT)
            .bind(GateStatus::TimedOut.as_str())
            .bind(SWEEP_RESOLVER)
            .bind(SWEEP_DETAIL)
            .bind(GateStatus::Pending.as_str())
            .fetch_all(&mut *connection)
            .await
            .map_err(error::query(CONTEXT_SWEEP))?;
        let count = swept.len();
        if count > 0 {
            tracing::info!(event = "approval_gates_expired_swept", count);
        }
        for gate in swept {
            if let Some(turn_id) = gate.turn_id.as_ref() {
                let actor = format!("continuation:{turn_id}");
                let request_json = serde_json::json!(af_wire::turn::QuestionAnswer {
                    message: std::borrow::Cow::Borrowed(SWEEP_ANSWER_TEXT),
                    asked_turn_id: std::borrow::Cow::Borrowed(turn_id.as_str()),
                })
                .to_string();
                let digest = af_core::etag::sha256_hex(request_json.as_bytes());
                let _recorded: Option<Uuid7> = sqlx::query_scalar(sql::RECORD_EXPIRED_TURN)
                    .bind(&gate.fleet_id)
                    .bind(&gate.workspace_id)
                    .bind(turn_id)
                    .bind(afd_turns::Producer::GateExpired.as_str())
                    .bind(gate.action_id.as_str())
                    .bind(&digest)
                    .bind(&actor)
                    .bind(af_wire::turn::TurnKind::Continuation.as_str())
                    .bind(af_core::turn::status::RECORDED)
                    .bind(&request_json)
                    .bind(SWEEP_ANSWER_TEXT)
                    .fetch_optional(&mut *connection)
                    .await
                    .map_err(error::query(CONTEXT_SWEEP))?;
            }
            let counters =
                afd_turns::view::fleet_counters_best_effort_on(&mut connection, &gate.fleet_id)
                    .await;
            self.announce(announce::Answer {
                fleet_id: &gate.fleet_id,
                gate_id: gate.gate_id.as_str(),
                turn_id: gate.turn_id.as_ref().map(Uuid7::as_str),
                status: GateStatus::TimedOut.as_str(),
                resolved_by: SWEEP_RESOLVER,
                pending_approvals: gate.pending_approvals,
                counters,
            })
            .await;
        }
        Ok(count)
    }

    /// Returns the earliest `expires_at` among currently unanswered gates, or `None`
    /// when no pending gate exists (allowing `cron:timers` to sleep indefinitely).
    ///
    /// # Errors
    /// Reports a datastore that would not answer.
    pub async fn next_expiring_gate(&self) -> Result<Option<jiff::Timestamp>> {
        let mut connection = self.database.acquire().await?;
        let next: Option<jiff_sqlx::Timestamp> = sqlx::query_scalar(sql::NEXT_EXPIRING_GATE)
            .fetch_one(&mut *connection)
            .await
            .map_err(error::query(CONTEXT_NEXT_EXPIRY))?;
        Ok(next.map(jiff_sqlx::Timestamp::to_jiff))
    }
}
