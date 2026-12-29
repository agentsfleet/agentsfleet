//! The turns a chat run carries: every finished turn of the fleet's thread
//! before the event, each with the tool calls its run made, as the model
//! will read them.
//!
//! A task's turn carries its task's id and title and none of its calls: the
//! chat reads it as the task's answer, not its own work.
//!
//! Read through [`Thread`], which [`Conversations`] implements with keyset
//! pages over the thread's finished rows and one batched call read per page,
//! so a read that fails is tested without a database. A read that fails
//! issues the run with no turns, because a follow-up answered without its
//! context beats one refused.
//!
//! No count, text or byte cap applies: a run carries its whole conversation,
//! and the model's window is the in-run compaction's (`af_context`). The run
//! frame ([`MESSAGE_BYTES_MAX`]) is the one bound, a transport limit: the read
//! stops at the turn whose calls pass one frame, so it never holds more than a
//! frame and that turn, and [`fit_frame`] drops an assignment's oldest turns,
//! then empties its oldest finished calls, until it fits one, and logs it.

use std::fmt::Debug;

use af_core::id::Uuid7;
use af_core::turn::status;
use afd_db::Db;
use afd_turns::view::Cursor;
use jiff_sqlx::ToSqlx as _;
use sqlx::PgConnection;

use crate::error::query;
use crate::run::sql::history::{SELECT_CALLS_OF_TURNS, SELECT_FINISHED_BEFORE};

#[path = "history_assignment.rs"]
mod assignment;
pub use assignment::{carries_history, turns_before};
pub(in crate::run) use assignment::{
    complete_history_page_on, history_unavailable, is_gate_asking_history, is_ordinary_history,
    turns_before_with_connection,
};

#[path = "history_frame.rs"]
mod frame;
pub use frame::fit_frame;
#[cfg(test)]
use frame::{CALL_CUT, EVENT_HISTORY_CUT, FRAME_ENVELOPE_BYTES};

#[path = "history_pages.rs"]
mod pages;
use pages::{finish_first_page_on, read, read_on};

#[path = "history_rows.rs"]
mod rows;
pub(super) use rows::call;
use rows::turn;
pub use rows::{CallRow, FinishedTurn};

/// The event a chat run issued without its turns is logged under.
pub(super) const EVENT_HISTORY_UNAVAILABLE: &str = "run_history_unavailable";
/// The finished turns one read takes, unless `[turns] history_page_size` says.
///
/// A bound on one statement's cost, not on the history, which is read page
/// after page until the thread or the frame runs out.
// limit: CX05
pub const HISTORY_PAGE_TURNS: i64 = 100;

/// The statuses a chat's next run reads a turn under.
///
/// A turn that asked a question or armed a timer settled for good: the answer
/// or the wake is a new turn, so leaving either out would drop the request
/// itself from every later one.
pub(super) const FINISHED: [&str; 4] = [
    status::PROCESSED,
    status::FLEET_ERROR,
    status::WAITING,
    status::SLEEPING,
];

/// A fleet's chat thread, read before one event.
#[async_trait::async_trait]
pub trait Thread: Send + Sync + Debug {
    /// Up to `limit` of `fleet`'s finished turns older than `at`, newest
    /// first. Finished is the read's own predicate, so a running or refused
    /// row never takes a place a turn could fill.
    ///
    /// # Errors
    /// A datastore that would not answer, or a row this build cannot read.
    async fn finished_before(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        at: &Cursor,
        after_sequence: Option<i64>,
        limit: i64,
    ) -> crate::Result<Vec<FinishedTurn>>;

    /// Every tool call `fleet`'s runs made for `turns` (newest first), stopping
    /// after the first turn whose calls push the page past `max_bytes`.
    ///
    /// # Errors
    /// As [`Self::finished_before`].
    async fn calls_of_turns(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turns: &[Uuid7],
        max_bytes: usize,
    ) -> crate::Result<Vec<CallRow>>;

    /// The finished turns one [`Self::finished_before`] read asks for.
    fn page_turns(&self) -> i64;

    /// Returns the page size when this implementation reads from `pool`, so a
    /// caller already holding a connection on `pool` can reuse it sequentially.
    fn page_turns_for_pool(&self, _pool: &Db) -> Option<i64> {
        None
    }
}

/// The fleet threads a chat run's history is read from, in Postgres.
#[derive(Debug, Clone)]
pub struct Conversations {
    database: Db,
    page_turns: i64,
}

impl Conversations {
    /// Reads through `database`.
    #[must_use]
    pub const fn new(database: Db) -> Self {
        Self {
            database,
            page_turns: HISTORY_PAGE_TURNS,
        }
    }

    /// Reads `turns` finished turns per statement.
    #[must_use]
    pub const fn with_page_turns(mut self, turns: i64) -> Self {
        self.page_turns = turns;
        self
    }
}

#[async_trait::async_trait]
impl Thread for Conversations {
    async fn finished_before(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        at: &Cursor,
        after_sequence: Option<i64>,
        limit: i64,
    ) -> crate::Result<Vec<FinishedTurn>> {
        let mut connection = self.database.acquire().await?;
        finished_before_on(&mut connection, workspace, fleet, at, after_sequence, limit).await
    }

    async fn calls_of_turns(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turns: &[Uuid7],
        max_bytes: usize,
    ) -> crate::Result<Vec<CallRow>> {
        if turns.is_empty() {
            return Ok(Vec::new());
        }
        let mut connection = self.database.acquire().await?;
        calls_of_turns_on(&mut connection, workspace, fleet, turns, max_bytes).await
    }

    fn page_turns(&self) -> i64 {
        self.page_turns
    }

    fn page_turns_for_pool(&self, pool: &Db) -> Option<i64> {
        self.database.same_pool(pool).then_some(self.page_turns)
    }
}

async fn finished_before_on(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
    at: &Cursor,
    after_sequence: Option<i64>,
    limit: i64,
) -> crate::Result<Vec<FinishedTurn>> {
    sqlx::query_as(SELECT_FINISHED_BEFORE)
        .bind(workspace)
        .bind(fleet)
        .bind(at.created_at.to_sqlx())
        .bind(&at.turn_id)
        .bind(FINISHED.as_slice())
        .bind(limit)
        .bind(after_sequence)
        .fetch_all(&mut *connection)
        .await
        .map_err(query("read a fleet's finished turns"))
}

async fn calls_of_turns_on(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
    turns: &[Uuid7],
    max_bytes: usize,
) -> crate::Result<Vec<CallRow>> {
    let budget = i64::try_from(max_bytes).unwrap_or(i64::MAX);
    sqlx::query_as(SELECT_CALLS_OF_TURNS)
        .bind(workspace)
        .bind(fleet)
        .bind(turns)
        .bind(budget)
        .fetch_all(&mut *connection)
        .await
        .map_err(query("read a page of earlier tool calls"))
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
