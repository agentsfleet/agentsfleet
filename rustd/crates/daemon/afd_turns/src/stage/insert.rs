//! The one turn statement, on whatever connection the caller holds.

use af_core::id::Uuid7;
use afd_state::FleetStatus;
use sqlx::PgConnection;

use super::verdict::{self, Answer, Bound};
use crate::admit::{Ledger, ReplyBinds};
use crate::error::{Result, query};
use crate::{IncomingTurn, Turns, sql};

const CONTEXT_ADMIT: &str = "admit one message";

/// What a question closed by a new message records as its resolver.
pub(crate) const CLOSED_BY: &str = "system:new_message";

/// What that question records as its detail.
const CLOSED_DETAIL: &str = "A new message was sent instead of an answer";

/// Whether a person typed this turn: a chat message no fleet sent.
fn from_a_person(turn: &IncomingTurn<'_>) -> bool {
    turn.event_type == af_wire::turn::TurnKind::Chat && !crate::view::is_fleet_actor(turn.actor)
}

/// What a new key is checked against beside the fleet's own row.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Gates<'a> {
    /// The sampled deployment estimate, compared with the ceiling.
    pub(crate) estimate: u64,
    /// The status a new key needs; `None` admits a fleet in any status.
    pub(crate) runnable: Option<FleetStatus>,
    /// Target execution lane when staging onto a non-chat lane; `None` targets the fleet chat lane.
    pub(crate) lane: Option<&'a Uuid7>,
}

impl Turns {
    /// Runs `admit_one.sql` and names its answer.
    pub(crate) async fn insert_on(
        &self,
        connection: &mut PgConnection,
        row_id: &Uuid7,
        turn: &IncomingTurn<'_>,
        key: Option<&str>,
        digest: &str,
        gates: Gates<'_>,
    ) -> Result<Ledger> {
        let Gates {
            estimate,
            runnable,
            lane,
        } = gates;
        let limit = self.budgets.deployment_backlog;
        let reply = ReplyBinds::from(turn.reply);
        let answer = sqlx::query_as::<_, Answer>(sql::ADMIT_ONE)
            .bind(row_id)
            .bind(turn.fleet)
            .bind(turn.workspace)
            .bind(turn.producer.as_str())
            .bind(key)
            .bind(digest)
            .bind(turn.actor)
            .bind(turn.event_type.as_str())
            .bind(turn.request_json)
            .bind(i64::try_from(limit).unwrap_or(i64::MAX))
            .bind(i64::try_from(estimate).unwrap_or(i64::MAX))
            .bind(reply.connector)
            .bind(reply.address)
            .bind(reply.inherited.as_ref())
            .bind(runnable.map(FleetStatus::as_str))
            .bind(af_core::turn::status::QUEUED)
            .bind(turn.sender_id)
            .bind(af_core::timer::cancel_condition::ANY)
            .bind(af_core::timer::cancel_condition::SENDER)
            .bind(lane)
            .bind(af_wire::durable_task::DurableTaskState::Ready.as_str())
            .bind(af_wire::durable_task::DurableTaskState::Blocked.as_str())
            .bind(af_wire::turn::TurnKind::Continuation.as_str())
            .bind(from_a_person(turn))
            .bind(afd_api_wire::approval::GATE_TYPE_QUESTION)
            .bind(afd_api_wire::approval::status::ARCHIVED)
            .bind(CLOSED_BY)
            .bind(CLOSED_DETAIL)
            .fetch_one(&mut *connection)
            .await
            .map_err(query(CONTEXT_ADMIT))?;
        verdict::decide(
            &answer,
            Bound {
                runnable,
                ceiling_open: estimate < limit,
                limit,
            },
        )
    }
}
