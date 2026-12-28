//! Asking-turn history carried by uncheckpointed gate continuations.

use std::borrow::Cow;

use af_core::id::Uuid7;
use af_wire::{
    access_verb::waiting_for_access,
    run::{EarlierCall, Turn},
    tool_detail::ItemStatus,
    turn::{QuestionAnswer, TurnKind, message_of},
};
use afd_api_wire::approval::{GATE_TYPE_ACCESS_RESTORE, GATE_TYPE_QUESTION};
use sqlx::PgConnection;

use super::super::{CallRow, call};
use super::unavailable;
use crate::{
    Result,
    error::query,
    run::{
        RunService,
        deliver::ContextConn,
        envelope::Acquired,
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
        .and_then(|[row]| call(row))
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
