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

use std::collections::BTreeMap;
use std::fmt::Debug;

use af_core::id::Uuid7;
use af_core::turn::status;
use af_wire::protocol::MESSAGE_BYTES_MAX;
use af_wire::run::Turn;
use afd_db::Db;
use afd_turns::view::Cursor;
use jiff_sqlx::ToSqlx as _;

use crate::error::query;
use crate::run::sql::history::{SELECT_CALLS_OF, SELECT_CALLS_OF_TURNS, SELECT_FINISHED_BEFORE};

#[path = "history_assignment.rs"]
mod assignment;
pub use assignment::{carries_history, turns_before};

#[path = "history_frame.rs"]
mod frame;
pub use frame::fit_frame;
#[cfg(test)]
use frame::{CALL_CUT, EVENT_HISTORY_CUT, FRAME_ENVELOPE_BYTES};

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
pub const HISTORY_PAGE_TURNS: i64 = 100;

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

    /// Every tool call `fleet`'s runs made for `turn`, in the order they
    /// were made. A tool name narrows the read to that tool's records.
    ///
    /// # Errors
    /// As [`Self::finished_before`].
    async fn calls_of(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turn: &Uuid7,
        tool: Option<&str>,
    ) -> crate::Result<Vec<CallRow>>;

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
        sqlx::query_as(SELECT_FINISHED_BEFORE)
            .bind(workspace)
            .bind(fleet)
            .bind(at.created_at.to_sqlx())
            .bind(&at.turn_id)
            .bind(status::PROCESSED)
            .bind(status::FLEET_ERROR)
            .bind(limit)
            .bind(after_sequence)
            .fetch_all(&mut *connection)
            .await
            .map_err(query("read a fleet's finished turns"))
    }

    async fn calls_of(
        &self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turn: &Uuid7,
        tool: Option<&str>,
    ) -> crate::Result<Vec<CallRow>> {
        let mut connection = self.database.acquire().await?;
        sqlx::query_as(SELECT_CALLS_OF)
            .bind(workspace)
            .bind(fleet)
            .bind(turn)
            .bind(tool)
            .fetch_all(&mut *connection)
            .await
            .map_err(query("read a fleet's earlier tool calls"))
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

    fn page_turns(&self) -> i64 {
        self.page_turns
    }
}

/// Non-task turn ids of `page` (newest first) up to the first turn whose own
/// stored bytes push past one frame.
fn page_call_ids(page: &[FinishedTurn], mut stored: usize) -> Vec<Uuid7> {
    let mut ids = Vec::new();
    for row in page {
        if row.durable_task_id.is_none() {
            ids.push(row.turn_id.clone());
        }
        stored += row.stored_bytes();
        if stored > MESSAGE_BYTES_MAX {
            break;
        }
    }
    ids
}

/// Every finished turn before `at`, oldest first, with its calls, read a page
/// at a time, newest first, until the thread ends or stored bytes pass one
/// frame. Each page reads its non-task calls in one bounded statement.
async fn read(
    thread: &dyn Thread,
    workspace: &Uuid7,
    fleet: &Uuid7,
    at: &Cursor,
    after_sequence: Option<i64>,
) -> crate::Result<(Vec<Turn<'static>>, usize)> {
    let mut newest_first = Vec::new();
    let mut stored = 0_usize;
    let mut cursor = at.clone();
    let page_turns = thread.page_turns();
    'pages: loop {
        let page = thread
            .finished_before(workspace, fleet, &cursor, after_sequence, page_turns)
            .await?;
        let ended = i64::try_from(page.len()).map_or(true, |read| read < page_turns);
        let Some(oldest) = page.last() else {
            break;
        };
        cursor = Cursor {
            created_at: oldest.created_at,
            turn_id: oldest.turn_id.clone(),
        };
        let ids = page_call_ids(&page, stored);
        let remaining = MESSAGE_BYTES_MAX.saturating_sub(stored);
        let mut by_turn: BTreeMap<Uuid7, Vec<CallRow>> = BTreeMap::new();
        if !ids.is_empty() {
            for call in thread
                .calls_of_turns(workspace, fleet, &ids, remaining)
                .await?
            {
                by_turn.entry(call.turn_id.clone()).or_default().push(call);
            }
        }
        for row in page {
            let made = if row.durable_task_id.is_some() {
                Vec::new()
            } else {
                by_turn.remove(&row.turn_id).unwrap_or_default()
            };
            stored += row.stored_bytes() + made.iter().map(CallRow::stored_bytes).sum::<usize>();
            newest_first.extend(turn(row, made));
            if stored > MESSAGE_BYTES_MAX {
                break 'pages;
            }
        }
        if ended {
            break;
        }
    }
    newest_first.reverse();
    Ok((newest_first, stored))
}

#[cfg(test)]
#[path = "history_tests.rs"]
mod tests;
