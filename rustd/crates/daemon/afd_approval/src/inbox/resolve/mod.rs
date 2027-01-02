//! Resolve an approval gate and deliver its answer to the turn that asked.

use std::borrow::Cow;

use af_core::id::Uuid7;
use afd_api_wire::approval::{GATE_TYPE_ACCESS_RESTORE, status};
use afd_api_wire::tail::{FleetCounters, TailFrame};
use tracing::Instrument as _;

use super::announce::Answer;
use super::row::StoredWin;
use super::{Inbox, Resolution, Resolved};
use crate::decision::Decision;
use crate::{Result, error};

pub(super) const CONTEXT_RESOLVE: &str = "gate.inbox.resolve";

const CONTEXT_CONTINUE: &str = "gate.inbox.continuation";

const CONTINUATION_ACTOR_PREFIX: &str = "continuation:";

const ACCESS_APPROVED: &str = "approved";

const ACCESS_DENIED: &str = "denied";

/// What answers the run a resolved gate kept waiting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Continues {
    /// An answered question: the answer is the gate's detail.
    Answer,
    /// An access-restore card a person approved or denied.
    Access {
        /// Whether the person approved restoring access.
        approved: bool,
    },
}

impl Continues {
    pub(super) fn of(status: &str, gate_type: &str) -> Option<Self> {
        if status == status::ANSWERED {
            Some(Self::Answer)
        } else if gate_type != GATE_TYPE_ACCESS_RESTORE {
            None
        } else if status == status::APPROVED {
            Some(Self::Access { approved: true })
        } else if status == status::DENIED {
            Some(Self::Access { approved: false })
        } else {
            None
        }
    }

    fn body(self, resolved: &Resolved, turn_id: &Uuid7) -> serde_json::Value {
        let message = match self {
            Self::Answer => Cow::Borrowed(resolved.detail.as_str()),
            Self::Access { approved: true } => Cow::Borrowed(ACCESS_APPROVED),
            Self::Access { approved: false } => Cow::Borrowed(ACCESS_DENIED),
        };
        serde_json::json!(af_wire::turn::QuestionAnswer {
            message,
            asked_turn_id: Cow::Borrowed(turn_id.as_str()),
        })
    }
}

/// The producer every answer turn is keyed under, by the gate's action.
pub(super) const ANSWER_PRODUCER: afd_turns::Producer = afd_turns::Producer::QuestionAnswer;

impl Inbox {
    /// Answers one gate, atomically, and lands the answer turn its waiting run is owed.
    ///
    /// # Errors
    /// Reports a datastore or queue failure.
    pub async fn resolve(
        &self,
        action: &str,
        outcome: Decision,
        by: &str,
        detail: &str,
        fleet: Option<&str>,
    ) -> Result<Resolution> {
        let outcome_name = outcome.as_str();
        self.resolve_inner(action, outcome, by, detail, fleet)
            .instrument(tracing::info_span!(
                "approval.resolve",
                outcome = outcome_name
            ))
            .await
    }

    /// Sample the turn backlog before taking a pooled connection for resolution.
    pub(crate) async fn continuation_slot(&self) -> Result<afd_turns::TurnSlot> {
        Ok(self.turns.prepare_slot().await?)
    }

    /// The active turn is the durable work queue. Its history, the decision and
    /// any access change must become visible to the scheduler together.
    pub(crate) async fn commit_resolution(
        &self,
        mut tx: sqlx::Transaction<'static, sqlx::Postgres>,
        row: StoredWin,
        slot: afd_turns::TurnSlot,
    ) -> Result<Resolved> {
        let mut resolved = Resolved::from(row.resolution);
        let continuation = if let Some(continues) =
            Continues::of(&resolved.status, &resolved.gate_type)
            && let Some(turn_id) = &resolved.turn_id
        {
            Some(
                self.stage_continuation(&mut tx, slot, &resolved, turn_id, continues)
                    .await?,
            )
        } else {
            None
        };
        tx.commit().await.map_err(error::query(CONTEXT_RESOLVE))?;

        let counters =
            afd_turns::view::fleet_counters_best_effort(&self.database, &resolved.fleet_id).await;
        if let Some(turn) = continuation {
            self.notify_continuation(&resolved, &turn, counters).await;
            resolved.continuation_turn_id = Some(turn.stored.id);
        }
        self.announce(Answer {
            fleet_id: &resolved.fleet_id,
            gate_id: resolved.gate_id.as_str(),
            turn_id: resolved.turn_id.as_ref().map(Uuid7::as_str),
            status: &resolved.status,
            resolved_by: &resolved.resolved_by,
            pending_approvals: row.pending_approvals,
            counters,
        })
        .await;
        Ok(resolved)
    }

    async fn stage_continuation(
        &self,
        connection: &mut sqlx::PgConnection,
        slot: afd_turns::TurnSlot,
        resolved: &Resolved,
        turn_id: &Uuid7,
        continues: Continues,
    ) -> Result<Continuation> {
        let actor = format!("{CONTINUATION_ACTOR_PREFIX}{turn_id}");
        let body = continues.body(resolved, turn_id);
        let request_json = body.to_string();
        let turn = afd_turns::IncomingTurn {
            producer: ANSWER_PRODUCER,
            key: afd_turns::Key::Repeated(resolved.action_id.as_str()),
            fleet: &resolved.fleet_id,
            workspace: &resolved.workspace_id,
            actor: &actor,
            event_type: af_wire::turn::TurnKind::Continuation,
            request_json: &request_json,
            reply: afd_turns::Reply::Inherit { turn_id },
            sender_id: None,
        };
        let admitted = self.turns.stage(connection, slot.bind(turn)).await?;
        let stored = admitted.stored;
        if admitted.replayed
            && (stored.fleet != resolved.fleet_id || stored.digest != turn.payload_digest())
        {
            return Err(error::ErrorKind::ContinuationConflict.into());
        }
        let opened: bool = sqlx::query_scalar(afd_turns::view::sql::INSERT_TURN)
            .bind(&resolved.fleet_id)
            .bind(&stored.id)
            .bind(&resolved.workspace_id)
            .bind(&actor)
            .bind(af_wire::turn::TurnKind::Continuation.as_str())
            .bind(sqlx::types::Json(body))
            .bind(turn_id)
            .bind(af_core::turn::status::RECEIVED)
            .fetch_one(connection)
            .await
            .map_err(error::query(CONTEXT_CONTINUE))?;
        Ok(Continuation {
            stored,
            actor,
            opened,
        })
    }

    async fn notify_continuation(
        &self,
        resolved: &Resolved,
        turn: &Continuation,
        counters: Option<FleetCounters>,
    ) {
        // After a lost wake the committed turn waits for another scheduling event.
        if let Err(fault) = self
            .turns
            .confirm(ANSWER_PRODUCER, resolved.action_id.as_str())
            .await
        {
            let error_code = fault.code();
            tracing::warn!(event = "continuation_wake_failed", %error_code);
        }
        if turn.opened {
            let frame = TailFrame::TurnReceived {
                turn_id: Cow::Borrowed(turn.stored.id.as_str()),
                actor: Cow::Borrowed(&turn.actor),
                event_type: Cow::Borrowed(af_wire::turn::TurnKind::Continuation.as_str()),
                created_at: turn.stored.created_at,
                message: None,
                message_trimmed: false,
                counters,
            };
            let subject = afd_bus::Subject::ThreadItems(resolved.fleet_id.clone());
            let publication = self.bus.publish_frame(&subject, &frame).await;
            afd_bus::observe_notification(&subject, publication);
        }
    }
}

#[derive(Debug)]
struct Continuation {
    stored: afd_turns::Repeated,
    actor: String,
    opened: bool,
}

mod stood;

#[cfg(test)]
mod tests;
