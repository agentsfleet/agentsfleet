//! Select the conversation an assignment carries. An access decision without a checkpoint
//! resumes from the asking turn. A host card also carries its refused reads.

use std::borrow::Cow;

use super::{CallRow, EVENT_HISTORY_UNAVAILABLE, Thread, read};
use af_core::id::Uuid7;
use af_observability::producers::fleet::history as metrics;
use af_wire::{
    access_verb::waiting_for_access,
    run::{EarlierCall, Turn},
    tool_detail::ItemStatus,
    turn::{QuestionAnswer, TurnKind, message_of},
};
use afd_api_wire::{approval::status, grant::grant_type};
use afd_turns::view::Cursor;
use sqlx::PgConnection;

use crate::{
    Result,
    error::query,
    run::{
        RunService,
        envelope::Acquired,
        pull::CheckedFleetWork,
        sql::history::{SELECT_ACCESS_ASKING_TURN, SELECT_ACCESS_CALL, SELECT_ANSWER_KEY},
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
    host: bool,
    service: Option<String>,
    call_run_id: Option<Uuid7>,
    call_number: Option<i64>,
    permits_silent_call: bool,
}

impl RunService {
    pub(in crate::run) async fn assignment_history(
        &self,
        checked: &CheckedFleetWork,
        checkpointed: bool,
    ) -> Vec<Turn<'static>> {
        let acquired = &checked.acquired;
        let carries = carries_history(checked.event_type, &acquired.actor);
        if checked.event_type != TurnKind::Continuation || checkpointed || carries {
            let at = Cursor {
                created_at: acquired.turn_created_at,
                turn_id: acquired.turn_id.clone(),
            };
            return turns_before(
                self.thread.as_ref(),
                &acquired.workspace_id,
                &acquired.fleet_id,
                &at,
                carries,
            )
            .await;
        }
        // The uncommon approval resume has its own SQL state. Keep it out of
        // the future stored by every ordinary assignment.
        Box::pin(self.access_asking_turn(acquired))
            .await
            .unwrap_or_else(|failure| unavailable(&failure, &acquired.fleet_id, &acquired.turn_id))
    }

    async fn access_asking_turn(&self, acquired: &Acquired) -> Result<Vec<Turn<'static>>> {
        let mut connection = self.runs.pool().acquire().await?;
        let Some((action, asked)) = answer_ids(&mut connection, acquired).await? else {
            return Ok(Vec::new());
        };
        let asking: Option<AskingTurn> = sqlx::query_as(SELECT_ACCESS_ASKING_TURN)
            .bind(&acquired.workspace_id)
            .bind(&acquired.fleet_id)
            .bind(&action)
            .bind(&asked)
            .bind(afd_approval::KIND_INTEGRATION_GRANT)
            .bind(grant_type::HOST)
            .bind(status::APPROVED)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query("read the access card's asking turn"))?;
        let Some(asking) = asking else {
            return Ok(Vec::new());
        };
        let calls = if asking.host {
            drop(connection);
            self.host_calls(acquired, &asking.call_turn_id).await
        } else {
            credential_call(&mut connection, acquired, &asking).await
        }
        .unwrap_or_else(|failure| unavailable(&failure, &acquired.fleet_id, &acquired.turn_id));
        let event_type = TurnKind::parse(&asking.kind);
        Ok(vec![Turn {
            sequence: u64::try_from(asking.sequence).unwrap_or_default(),
            actor: Cow::Owned(asking.actor),
            event_type,
            message: Cow::Owned(message_of(&asking.request).into_owned()),
            images: if event_type == Some(TurnKind::Chat) {
                af_wire::turn::images_of(&asking.request)
            } else {
                Vec::new()
            },
            calls,
            answer: Cow::Owned(asking.answer),
        }])
    }

    async fn host_calls(
        &self,
        acquired: &Acquired,
        turn: &Uuid7,
    ) -> Result<Vec<EarlierCall<'static>>> {
        Ok(self
            .thread
            .calls_of(
                &acquired.workspace_id,
                &acquired.fleet_id,
                turn,
                Some("web_fetch"),
            )
            .await?
            .into_iter()
            .filter(|call| call.status == ItemStatus::Failed.as_str())
            .filter_map(super::call)
            .collect())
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
    let mut rows = sqlx::query_as::<_, CallRow>(SELECT_ACCESS_CALL)
        .bind(&acquired.workspace_id)
        .bind(&acquired.fleet_id)
        .bind(&asking.call_turn_id)
        .bind(&asking.call_run_id)
        .bind(asking.call_number)
        .bind(ItemStatus::Succeeded.as_str())
        .bind(waiting_for_access(service))
        .bind(service)
        .bind(asking.permits_silent_call)
        .fetch_all(connection)
        .await
        .map_err(query("read the tool call that asked for access"))?;
    // Older cards can match more than one waiting call. A decision belongs
    // to only one call, so ambiguous records cannot stand in for it.
    if rows.len() != 1 {
        return Ok(Vec::new());
    }
    let Some(mut request) = rows.pop().and_then(super::call) else {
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

async fn answer_ids(
    connection: &mut PgConnection,
    acquired: &Acquired,
) -> Result<Option<(Uuid7, Uuid7)>> {
    let asked = serde_json::from_str::<QuestionAnswer<'_>>(&acquired.request_json)
        .ok()
        .and_then(|answer| Uuid7::parse(&answer.asked_turn_id).ok());
    let Some(asked) = asked else { return Ok(None) };
    let key: Option<String> = sqlx::query_scalar(SELECT_ANSWER_KEY)
        .bind(&acquired.workspace_id)
        .bind(&acquired.fleet_id)
        .bind(&acquired.turn_id)
        .bind(afd_turns::Producer::QuestionAnswer.as_str())
        .fetch_optional(connection)
        .await
        .map_err(query("read the continuation producer key"))?;
    Ok(key
        .and_then(|key| Uuid7::parse(&key).ok())
        .map(|action| (action, asked)))
}

/// Whether a run of this turn opens on the fleet's conversation: a chat turn,
/// and a durable task's continuation, which works like one.
#[must_use]
pub fn carries_history(event_type: TurnKind, actor: &str) -> bool {
    event_type == TurnKind::Chat
        || (event_type == TurnKind::Continuation
            && actor.starts_with(crate::durable_task::CONTINUATION_ACTOR))
}

/// Read the ordinary history before `at` when `carries`; nothing otherwise.
pub async fn turns_before(
    thread: &dyn Thread,
    workspace: &Uuid7,
    fleet: &Uuid7,
    at: &Cursor,
    carries: bool,
) -> Vec<Turn<'static>> {
    if !carries {
        return Vec::new();
    }
    // Boxed: the page walk holds a row across each call read, and every
    // issue path awaits this.
    match Box::pin(read(thread, workspace, fleet, at)).await {
        Ok((turns, bytes)) => {
            metrics::carried(bytes);
            turns
        }
        Err(failure) => unavailable(&failure, fleet, &at.turn_id),
    }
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
