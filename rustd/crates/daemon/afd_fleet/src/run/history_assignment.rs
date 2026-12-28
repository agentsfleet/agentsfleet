//! Select the conversation an assignment carries. A gate answer without a checkpoint
//! carries the asking turn.

use std::borrow::Cow;

use super::{
    CallRow, EVENT_HISTORY_UNAVAILABLE, FinishedTurn, Thread, finish_first_page_on, read, read_on,
};
use af_core::id::Uuid7;
use af_observability::producers::fleet::history as metrics;
use af_wire::{
    access_verb::waiting_for_access,
    run::{EarlierCall, Turn},
    tool_detail::ItemStatus,
    turn::{QuestionAnswer, TurnKind, message_of},
};
use afd_api_wire::approval::{GATE_TYPE_ACCESS_RESTORE, GATE_TYPE_QUESTION};
use afd_turns::view::Cursor;
use sqlx::PgConnection;

use crate::{
    Result,
    error::query,
    run::{
        RunService,
        deliver::ContextConn,
        envelope::{Acquired, HeadKind},
        pull::CheckedFleetWork,
        sql::history::{SELECT_ACCESS_CALL, SELECT_ANSWER_KEY, SELECT_GATE_ASKING_TURN},
    },
};

#[derive(sqlx::FromRow)]
struct AskingTurn {
    sequence: i64,
    actor: String,
    kind: String,
    request: String,
    answer: String,
    call_turn_id: Uuid7,
    access: bool,
    service: Option<String>,
    call_run_id: Option<Uuid7>,
    call_number: Option<i64>,
}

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

    pub(in crate::run) async fn gate_asking_history_on(
        &self,
        conn: &mut ContextConn<'_>,
        acquired: &Acquired,
    ) -> Vec<Turn<'static>> {
        // The uncommon approval resume has its own SQL state. Keep it out of
        // the future stored by every ordinary assignment.
        Box::pin(self.gate_asking_turn(conn, acquired))
            .await
            .unwrap_or_else(|failure| unavailable(&failure, &acquired.fleet_id, &acquired.turn_id))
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

    async fn gate_asking_turn(
        &self,
        conn: &mut ContextConn<'_>,
        acquired: &Acquired,
    ) -> Result<Vec<Turn<'static>>> {
        let Some(asked) = asked_turn_id(&acquired.request_json) else {
            return Ok(Vec::new());
        };
        let connection = conn.get().await?;
        let Some(action) = answer_action(connection, acquired).await? else {
            return Ok(Vec::new());
        };
        let asking: Option<AskingTurn> = sqlx::query_as(SELECT_GATE_ASKING_TURN)
            .bind(&acquired.workspace_id)
            .bind(&acquired.fleet_id)
            .bind(&action)
            .bind(&asked)
            .bind(GATE_TYPE_ACCESS_RESTORE)
            .bind(GATE_TYPE_QUESTION)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query("read the gate's asking turn"))?;
        let Some(asking) = asking else {
            return Ok(Vec::new());
        };
        let calls = if asking.access {
            credential_call(connection, acquired, &asking).await
        } else {
            Ok(Vec::new())
        }
        .unwrap_or_else(|failure| unavailable(&failure, &acquired.fleet_id, &acquired.turn_id));
        let event_type = TurnKind::parse(&asking.kind);
        Ok(vec![Turn {
            sequence: u64::try_from(asking.sequence).unwrap_or_default(),
            actor: Cow::Owned(asking.actor),
            event_type,
            message: Cow::Owned(message_of(&asking.request).into_owned()),
            uploads: if event_type == Some(TurnKind::Chat) {
                af_wire::turn::uploads_of(&asking.request)
                    .into_iter()
                    .map(|id| af_wire::run::RunUpload {
                        id,
                        name: None,
                        media_type: String::new(),
                        size_bytes: 0,
                        sha256: String::new(),
                        url: None,
                    })
                    .collect()
            } else {
                Vec::new()
            },
            calls,
            answer: Cow::Owned(asking.answer),
            task: None,
        }])
    }
}

async fn credential_call(
    connection: &mut PgConnection,
    acquired: &Acquired,
    asking: &AskingTurn,
) -> Result<Vec<EarlierCall<'static>>> {
    let Some(service) = asking.service.as_deref() else {
        return Ok(Vec::new());
    };
    let rows = sqlx::query_as::<_, CallRow>(SELECT_ACCESS_CALL)
        .bind(&acquired.workspace_id)
        .bind(&acquired.fleet_id)
        .bind(&asking.call_turn_id)
        .bind(&asking.call_run_id)
        .bind(asking.call_number)
        .bind(ItemStatus::Succeeded.as_str())
        .bind(waiting_for_access(service))
        .bind(service)
        .fetch_all(connection)
        .await
        .map_err(query("read the tool call that asked for access"))?;
    // Older cards can match more than one waiting call. A decision belongs
    // to only one call, so ambiguous records cannot stand in for it.
    let Some(mut request) = <[CallRow; 1]>::try_from(rows)
        .ok()
        .and_then(|[row]| super::call(row))
    else {
        return Ok(Vec::new());
    };
    let answer = message_of(&acquired.request_json);
    let output = request.output.to_mut();
    if !output.is_empty() {
        output.push_str("\n\n");
    }
    output.push_str("The access request was ");
    output.push_str(&answer);
    output.push('.');
    Ok(vec![request])
}

fn asked_turn_id(request_json: &str) -> Option<Uuid7> {
    let answer = serde_json::from_str::<QuestionAnswer<'_>>(request_json).ok()?;
    Uuid7::parse(&answer.asked_turn_id).ok()
}

async fn answer_action(
    connection: &mut PgConnection,
    acquired: &Acquired,
) -> Result<Option<Uuid7>> {
    let key: Option<String> = sqlx::query_scalar(SELECT_ANSWER_KEY)
        .bind(&acquired.workspace_id)
        .bind(&acquired.fleet_id)
        .bind(&acquired.turn_id)
        .bind(afd_turns::Producer::QuestionAnswer.as_str())
        .fetch_optional(connection)
        .await
        .map_err(query("read the continuation producer key"))?;
    Ok(key.and_then(|key| Uuid7::parse(&key).ok()))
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
