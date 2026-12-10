//! Select the conversation an assignment carries. A gate answer without a checkpoint
//! carries the asking turn. A host card also carries its refused reads.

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
use afd_api_wire::{
    approval::{GATE_TYPE_QUESTION, status},
    grant::grant_type,
};
use afd_turns::view::Cursor;
use sqlx::PgConnection;

use crate::{
    Result,
    error::query,
    run::{
        RunService,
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
        after_sequence: Option<i64>,
    ) -> Vec<Turn<'static>> {
        let acquired = &checked.acquired;
        if acquired.opened.head == HeadKind::DurableTask {
            return Vec::new();
        }
        let carries = carries_history(checked.event_type);
        if checked.event_type != TurnKind::Continuation || checkpointed {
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
                after_sequence,
            )
            .await;
        }
        // The uncommon approval resume has its own SQL state. Keep it out of
        // the future stored by every ordinary assignment.
        Box::pin(self.gate_asking_turn(acquired))
            .await
            .unwrap_or_else(|failure| unavailable(&failure, &acquired.fleet_id, &acquired.turn_id))
    }

    async fn gate_asking_turn(&self, acquired: &Acquired) -> Result<Vec<Turn<'static>>> {
        let Some(asked) = asked_turn_id(&acquired.request_json) else {
            return Ok(Vec::new());
        };
        let mut connection = self.runs.pool().acquire().await?;
        let Some(action) = answer_action(&mut connection, acquired).await? else {
            return Ok(Vec::new());
        };
        let asking: Option<AskingTurn> = sqlx::query_as(SELECT_GATE_ASKING_TURN)
            .bind(&acquired.workspace_id)
            .bind(&acquired.fleet_id)
            .bind(&action)
            .bind(&asked)
            .bind(afd_approval::KIND_INTEGRATION_GRANT)
            .bind(grant_type::HOST)
            .bind(status::APPROVED)
            .bind(GATE_TYPE_QUESTION)
            .fetch_optional(&mut *connection)
            .await
            .map_err(query("read the gate's asking turn"))?;
        let Some(asking) = asking else {
            return Ok(Vec::new());
        };
        let calls = if !asking.access {
            Ok(Vec::new())
        } else if asking.host {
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
            task: None,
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
    let rows = sqlx::query_as::<_, CallRow>(SELECT_ACCESS_CALL)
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
    match Box::pin(read(thread, workspace, fleet, at, after_sequence)).await {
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

#[cfg(all(test, feature = "test-util"))]
mod tests {
    use af_core::test_util::trace::Capture;
    use af_wire::turn::TurnKind;

    use super::EVENT_HISTORY_UNAVAILABLE;
    use crate::run::{
        envelope::HeadKind, installed, pull::CheckedFleetWork, start_check, test_dead,
    };

    fn checked(head: HeadKind, request_json: &str) -> CheckedFleetWork {
        let mut acquired = test_dead::acquired();
        TurnKind::Continuation
            .as_str()
            .clone_into(&mut acquired.event_type);
        request_json.clone_into(&mut acquired.request_json);
        acquired.opened.head = head;
        CheckedFleetWork {
            attempt_id: test_dead::id(9),
            acquired,
            installed: installed::Installed {
                workspace_id: test_dead::id(2),
                name: "Support triage".to_owned(),
                model_ref: "anthropic/claude-opus-5".to_owned(),
                http_egress: af_fleet_runtime::config::HttpEgress::Restricted,
                package_domains: false,
            },
            event_type: TurnKind::Continuation,
            resolved: afd_credential::provider::Resolved::new(
                afd_billing::Posture::Platform,
                "anthropic".into(),
                "claude-opus-5".into(),
                200_000,
                None,
                af_crypto::secret::SecretString::new("sk-ant-not-a-real-key".to_owned()),
            ),
            billed: start_check::Billed {
                tenant_id: test_dead::id(3),
                posture: afd_billing::Posture::Platform,
                provider: "anthropic".into(),
                model: "claude-opus-5".into(),
            },
        }
    }

    // Value: protects=a durable task continuation or non-question continuation
    // returns empty history without acquiring a database pool connection;
    // fails_when=assignment_history enters access_asking_turn and acquires a
    // connection before checking head kind or parsing QuestionAnswer;
    // why_new=§1 left task continuations acquiring a second pool connection;
    // seam=`RunService::assignment_history` over a dead database pool.
    #[tokio::test]
    async fn a_task_or_non_question_continuation_never_acquires_a_connection() {
        let capture = Capture::install();
        let plane = test_dead::plane();

        let task_turns = plane
            .assignment_history(
                &checked(
                    HeadKind::DurableTask,
                    r#"{"durable_task_id":"01924f4e-0000-7000-8000-0000000000a1"}"#,
                ),
                false,
                None,
            )
            .await;
        let plain_turns = plane
            .assignment_history(
                &checked(HeadKind::Plain, r#"{"message":"continue"}"#),
                false,
                None,
            )
            .await;

        assert!(task_turns.is_empty(), "{task_turns:?}");
        assert!(plain_turns.is_empty(), "{plain_turns:?}");
        let failures: Vec<_> = capture
            .events()
            .into_iter()
            .filter(|line| line.field("event") == Some(EVENT_HISTORY_UNAVAILABLE))
            .collect();
        assert!(
            failures.is_empty(),
            "continuation with no question answer must not touch the pool: {failures:?}"
        );
    }
}
