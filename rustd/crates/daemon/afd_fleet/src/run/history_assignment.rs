//! Select the conversation an assignment carries. A gate answer without a checkpoint
//! carries the asking turn.

#[path = "history_assignment_gate.rs"]
mod gate;

use super::{
    CallRow, EVENT_HISTORY_UNAVAILABLE, FinishedTurn, Thread, finish_first_page_on, read, read_on,
};
use af_core::id::Uuid7;
use af_observability::producers::fleet::history as metrics;
use af_wire::{run::Turn, turn::TurnKind};
use afd_turns::view::Cursor;
use sqlx::PgConnection;

use crate::{
    Result,
    run::{
        RunService,
        deliver::ContextConn,
        envelope::{Acquired, HeadKind},
        pull::CheckedFleetWork,
    },
};

impl RunService {
    #[cfg(test)]
    pub(in crate::run) async fn assignment_history(
        &self,
        checked: &CheckedFleetWork,
        checkpointed: bool,
        after_sequence: Option<i64>,
    ) -> Vec<Turn<'static>> {
        let mut conn = ContextConn::new(self.runs.pool());
        self.assignment_history_on(&mut conn, checked, checkpointed, after_sequence)
            .await
    }

    pub(in crate::run) async fn assignment_history_on(
        &self,
        conn: &mut ContextConn<'_>,
        checked: &CheckedFleetWork,
        checkpointed: bool,
        after_sequence: Option<i64>,
    ) -> Vec<Turn<'static>> {
        let acquired = &checked.acquired;
        if is_ordinary_history(acquired, checked.event_type) {
            let at = Cursor {
                created_at: acquired.turn_created_at,
                turn_id: acquired.turn_id.clone(),
            };
            if let Some(page_turns) = self.thread.page_turns_for_pool(self.runs.pool()) {
                return turns_before_on(
                    conn,
                    &acquired.workspace_id,
                    &acquired.fleet_id,
                    &at,
                    after_sequence,
                    page_turns,
                )
                .await;
            }
            conn.release();
            return turns_before(
                self.thread.as_ref(),
                &acquired.workspace_id,
                &acquired.fleet_id,
                &at,
                true,
                after_sequence,
            )
            .await;
        }
        if is_gate_asking_history(acquired, checked.event_type, checkpointed) {
            return self.gate_asking_history_on(conn, acquired).await;
        }
        Vec::new()
    }
}

/// Whether a run of this turn opens on the fleet's conversation: a chat turn
/// only. A task's run opens on its own saved conversation, since a task
/// handed the fleet's chat read the chat's turns as its own.
#[must_use]
pub fn carries_history(event_type: TurnKind) -> bool {
    event_type == TurnKind::Chat
}

/// Whether this assignment carries ordinary conversation history from `loops.done_turns`.
#[must_use]
pub(in crate::run) fn is_ordinary_history(acquired: &Acquired, event_type: TurnKind) -> bool {
    acquired.opened.head != HeadKind::DurableTask && carries_history(event_type)
}

/// Whether this assignment carries the asking turn of an uncheckpointed gate continuation.
#[must_use]
pub(in crate::run) fn is_gate_asking_history(
    acquired: &Acquired,
    event_type: TurnKind,
    checkpointed: bool,
) -> bool {
    acquired.opened.head != HeadKind::DurableTask
        && event_type == TurnKind::Continuation
        && !checkpointed
}

/// Read the ordinary history before `at` when `carries`; nothing otherwise.
/// When `after_sequence` is set, skips turns already covered by a saved compaction.
pub async fn turns_before(
    thread: &dyn Thread,
    workspace: &Uuid7,
    fleet: &Uuid7,
    at: &Cursor,
    carries: bool,
    after_sequence: Option<i64>,
) -> Vec<Turn<'static>> {
    if !carries {
        return Vec::new();
    }
    // Boxed: the page walk holds a row across each call read, and every
    // issue path awaits this.
    finish_history_read(
        Box::pin(read(thread, workspace, fleet, at, after_sequence)).await,
        fleet,
        &at.turn_id,
    )
}

async fn turns_before_on(
    conn: &mut ContextConn<'_>,
    workspace: &Uuid7,
    fleet: &Uuid7,
    at: &Cursor,
    after_sequence: Option<i64>,
    page_turns: i64,
) -> Vec<Turn<'static>> {
    let connection = match conn.get().await {
        Ok(connection) => connection,
        Err(failure) => return unavailable(&failure, fleet, &at.turn_id),
    };
    turns_before_with_connection(connection, workspace, fleet, at, after_sequence, page_turns).await
}

pub(in crate::run) async fn turns_before_with_connection(
    connection: &mut PgConnection,
    workspace: &Uuid7,
    fleet: &Uuid7,
    at: &Cursor,
    after_sequence: Option<i64>,
    page_turns: i64,
) -> Vec<Turn<'static>> {
    finish_history_read(
        Box::pin(read_on(
            connection,
            workspace,
            fleet,
            at,
            after_sequence,
            page_turns,
        ))
        .await,
        fleet,
        &at.turn_id,
    )
}

pub(in crate::run) async fn complete_history_page_on(
    connection: &mut PgConnection,
    acquired: &Acquired,
    after_sequence: Option<i64>,
    page_turns: i64,
    first_page: Vec<FinishedTurn>,
    first_calls: Vec<CallRow>,
) -> Vec<Turn<'static>> {
    finish_history_read(
        Box::pin(finish_first_page_on(
            connection,
            &acquired.workspace_id,
            &acquired.fleet_id,
            after_sequence,
            page_turns,
            first_page,
            first_calls,
        ))
        .await,
        &acquired.fleet_id,
        &acquired.turn_id,
    )
}

fn finish_history_read(
    result: Result<(Vec<Turn<'static>>, usize)>,
    fleet: &Uuid7,
    turn: &Uuid7,
) -> Vec<Turn<'static>> {
    match result {
        Ok((turns, bytes)) => {
            metrics::carried(bytes);
            turns
        }
        Err(failure) => unavailable(&failure, fleet, turn),
    }
}

pub(in crate::run) fn history_unavailable(failure: &crate::Error, fleet: &Uuid7, turn: &Uuid7) {
    let _: Vec<()> = unavailable(failure, fleet, turn);
}

fn unavailable<T>(failure: &crate::Error, fleet: &Uuid7, turn: &Uuid7) -> Vec<T> {
    metrics::read_failed();
    let error_code = failure.code().as_str();
    let fleet_id = fleet.as_str();
    let agentsfleet_turn_id = turn.as_str();
    let event = EVENT_HISTORY_UNAVAILABLE;
    tracing::warn!(error_code, fleet_id, agentsfleet_turn_id, event);
    Vec::new()
}

#[cfg(all(test, feature = "test-util"))]
#[path = "history_assignment_tests.rs"]
mod tests;
