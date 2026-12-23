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

    /// Completes continuation admission and live-tail announcement for a gate
    /// resolved atomically by `AccessRestrictions::restore`.
    pub(crate) async fn complete_won(&self, row: StoredWin) -> Result<Resolved> {
        self.won(row).await
    }

    async fn won(&self, row: StoredWin) -> Result<Resolved> {
        let pending_approvals = row.pending_approvals;
        let mut resolved = Resolved::from(row.resolution);
        let (continuation, continued_counters) = if let Some(continues) =
            Continues::of(&resolved.status, &resolved.gate_type)
            && let Some(turn_id) = resolved.turn_id.clone()
        {
            match self.continue_from(&resolved, &turn_id, continues).await {
                Ok((id, counters)) => (Ok(id), counters),
                Err(fault) => (Err(fault), None),
            }
        } else {
            (Ok(None), None)
        };
        let counters = match continued_counters {
            Some(counters) => Some(counters),
            None => {
                afd_turns::view::fleet_counters_best_effort(&self.database, &resolved.fleet_id)
                    .await
            }
        };
        self.announce(Answer {
            fleet_id: &resolved.fleet_id,
            gate_id: resolved.gate_id.as_str(),
            turn_id: resolved.turn_id.as_ref().map(Uuid7::as_str),
            status: &resolved.status,
            resolved_by: &resolved.resolved_by,
            pending_approvals,
            counters,
        })
        .await;
        resolved.continuation_turn_id = continuation?;
        Ok(resolved)
    }

    async fn continue_from(
        &self,
        resolved: &Resolved,
        turn_id: &Uuid7,
        continues: Continues,
    ) -> Result<(Option<Uuid7>, Option<FleetCounters>)> {
        let actor = format!("{CONTINUATION_ACTOR_PREFIX}{turn_id}");
        let kind = af_wire::turn::TurnKind::Continuation.as_str();
        let body = continues.body(resolved, turn_id);
        let request_json = body.to_string();
        let admitted = self
            .turns
            .admit(afd_turns::IncomingTurn {
                producer: ANSWER_PRODUCER,
                key: afd_turns::Key::Repeated(resolved.action_id.as_str()),
                fleet: &resolved.fleet_id,
                workspace: &resolved.workspace_id,
                actor: actor.as_str(),
                event_type: af_wire::turn::TurnKind::Continuation,
                request_json: &request_json,
                reply: afd_turns::Reply::Inherit { turn_id },
                sender_id: None,
            })
            .await?;

        let (inserted, counters) = self
            .insert_continuation(resolved, &admitted.stored.id, &actor, turn_id, body)
            .await?;
        if inserted {
            let frame = TailFrame::TurnReceived {
                turn_id: Cow::Borrowed(admitted.stored.id.as_str()),
                actor: Cow::Borrowed(&actor),
                event_type: Cow::Borrowed(kind),
                created_at: admitted.stored.created_at,
                message: None,
                message_trimmed: false,
                counters,
            };
            let subject = afd_bus::Subject::ThreadItems(resolved.fleet_id.clone());
            let publication = self.bus.publish_frame(&subject, &frame).await;
            afd_bus::observe_notification(&subject, publication);
        }

        Ok((Some(admitted.stored.id), counters))
    }

    async fn insert_continuation(
        &self,
        resolved: &Resolved,
        stored_id: &Uuid7,
        actor: &str,
        turn_id: &Uuid7,
        body: serde_json::Value,
    ) -> Result<(bool, Option<FleetCounters>)> {
        let mut connection = self.database.acquire().await?;
        let landed = sqlx::query_as::<_, Landed>(afd_turns::view::sql::INSERT_TURN)
            .bind(&resolved.fleet_id)
            .bind(stored_id)
            .bind(&resolved.workspace_id)
            .bind(actor)
            .bind(af_wire::turn::TurnKind::Continuation.as_str())
            .bind(sqlx::types::Json(body))
            .bind(turn_id)
            .bind(af_core::turn::status::RECEIVED)
            .fetch_one(&mut *connection)
            .await
            .map_err(error::query(CONTEXT_CONTINUE))?;
        let inserted = landed.inserted;
        let counters = if inserted {
            afd_turns::view::fleet_counters_best_effort_on(&mut connection, &resolved.fleet_id)
                .await
        } else {
            None
        };
        Ok((inserted, counters))
    }
}

#[derive(Debug, sqlx::FromRow)]
struct Landed {
    inserted: bool,
}

mod stood;

#[cfg(test)]
mod tests;
