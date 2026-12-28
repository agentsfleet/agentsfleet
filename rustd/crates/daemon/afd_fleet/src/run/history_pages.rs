//! Page-walking history reads shared between [`Thread`] mocks and caller-held connections.

use std::collections::BTreeMap;

use af_core::id::Uuid7;
use af_wire::protocol::MESSAGE_BYTES_MAX;
use af_wire::run::Turn;
use afd_turns::view::Cursor;
use sqlx::PgConnection;

use super::{CallRow, FinishedTurn, Thread, calls_of_turns_on, finished_before_on, turn};

enum Source<'a> {
    Thread(&'a dyn Thread),
    Conn(&'a mut PgConnection, i64),
}

impl Source<'_> {
    fn page_turns(&self) -> i64 {
        match self {
            Self::Thread(thread) => thread.page_turns(),
            Self::Conn(_, page_turns) => *page_turns,
        }
    }

    async fn finished_before(
        &mut self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        at: &Cursor,
        after_sequence: Option<i64>,
        limit: i64,
    ) -> crate::Result<Vec<FinishedTurn>> {
        match self {
            Self::Thread(thread) => {
                thread
                    .finished_before(workspace, fleet, at, after_sequence, limit)
                    .await
            }
            Self::Conn(connection, _) => {
                finished_before_on(connection, workspace, fleet, at, after_sequence, limit).await
            }
        }
    }

    async fn calls_of_turns(
        &mut self,
        workspace: &Uuid7,
        fleet: &Uuid7,
        turns: &[Uuid7],
        max_bytes: usize,
    ) -> crate::Result<Vec<CallRow>> {
        match self {
            Self::Thread(thread) => {
                thread
                    .calls_of_turns(workspace, fleet, turns, max_bytes)
                    .await
            }
            Self::Conn(connection, _) => {
                calls_of_turns_on(connection, workspace, fleet, turns, max_bytes).await
            }
        }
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

fn append_page(
    page: Vec<FinishedTurn>,
    calls: Vec<CallRow>,
    newest_first: &mut Vec<Turn<'static>>,
    stored: &mut usize,
) -> bool {
    let mut by_turn: BTreeMap<Uuid7, Vec<CallRow>> = BTreeMap::new();
    for call in calls {
        by_turn.entry(call.turn_id.clone()).or_default().push(call);
    }
    for row in page {
        let made = if row.durable_task_id.is_some() {
            Vec::new()
        } else {
            by_turn.remove(&row.turn_id).unwrap_or_default()
        };
        *stored += row.stored_bytes() + made.iter().map(CallRow::stored_bytes).sum::<usize>();
        newest_first.extend(turn(row, made));
        if *stored > MESSAGE_BYTES_MAX {
            return true;
        }
    }
    false
}

/// Every finished turn before `at`, oldest first, with its calls, read a page
/// at a time, newest first, until the thread ends or stored bytes pass one
/// frame. Each page reads its non-task calls in one bounded statement.
pub(super) async fn read(
    thread: &dyn Thread,
    workspace: &Uuid7,
    fleet: &Uuid7,
    at: &Cursor,
    after_sequence: Option<i64>,
) -> crate::Result<(Vec<Turn<'static>>, usize)> {
    read_from(Source::Thread(thread), workspace, fleet, at, after_sequence).await
}

/// As [`read`], executing every page and batched call lookup sequentially on
/// a single caller-held connection.
pub(super) async fn read_on(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
    at: &Cursor,
    after_sequence: Option<i64>,
    page_turns: i64,
) -> crate::Result<(Vec<Turn<'static>>, usize)> {
    read_from(
        Source::Conn(connection, page_turns),
        workspace,
        fleet,
        at,
        after_sequence,
    )
    .await
}

/// Completes a history read whose first page of finished turns and calls was
/// already fetched by the folded assignment-context query, walking page 2+ on
/// `connection` only when page 1 filled `page_turns` and stayed within
/// [`MESSAGE_BYTES_MAX`].
pub(super) async fn finish_first_page_on(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
    after_sequence: Option<i64>,
    page_turns: i64,
    first_page: Vec<FinishedTurn>,
    first_calls: Vec<CallRow>,
) -> crate::Result<(Vec<Turn<'static>>, usize)> {
    let mut newest_first = Vec::new();
    let mut stored = 0_usize;
    let ended = i64::try_from(first_page.len()).map_or(true, |read| read < page_turns);
    let Some(oldest) = first_page.last() else {
        return Ok((newest_first, stored));
    };
    let next_cursor = Cursor {
        created_at: oldest.created_at,
        turn_id: oldest.turn_id.clone(),
    };
    if append_page(first_page, first_calls, &mut newest_first, &mut stored) || ended {
        newest_first.reverse();
        return Ok((newest_first, stored));
    }
    read_more(
        Source::Conn(connection, page_turns),
        workspace,
        fleet,
        next_cursor,
        after_sequence,
        newest_first,
        stored,
    )
    .await
}

async fn read_from(
    source: Source<'_>,
    workspace: &Uuid7,
    fleet: &Uuid7,
    at: &Cursor,
    after_sequence: Option<i64>,
) -> crate::Result<(Vec<Turn<'static>>, usize)> {
    read_more(
        source,
        workspace,
        fleet,
        at.clone(),
        after_sequence,
        Vec::new(),
        0,
    )
    .await
}

async fn read_more(
    mut source: Source<'_>,
    workspace: &Uuid7,
    fleet: &Uuid7,
    mut cursor: Cursor,
    after_sequence: Option<i64>,
    mut newest_first: Vec<Turn<'static>>,
    mut stored: usize,
) -> crate::Result<(Vec<Turn<'static>>, usize)> {
    let page_turns = source.page_turns();
    loop {
        let page = source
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
        let calls = if ids.is_empty() {
            Vec::new()
        } else {
            source
                .calls_of_turns(workspace, fleet, &ids, remaining)
                .await?
        };
        if append_page(page, calls, &mut newest_first, &mut stored) || ended {
            break;
        }
    }
    newest_first.reverse();
    Ok((newest_first, stored))
}
