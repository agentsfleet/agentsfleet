//! Cross-lane subagent messaging (`send_message`) with atomic timer early-cancel
//! and idle-lane wakeup.

use af_core::id::Uuid7;
use af_observability::metrics::label::subagent::SubagentMessageDirection;
use af_observability::producers;
use af_wire::turn::TurnKind;
use afd_db::Precondition as _;
use jiff::Timestamp;
use sqlx::Connection as _;

use crate::error::{Result, query, stale_fence};
use crate::run::Standing;
use crate::run::store::Runs;
use crate::run::write_fence::WriteFence;

use super::{LaneLineage, SubagentRefusal, sql};

const CONTEXT_MESSAGE: &str = "send subagent message";

/// Validated input for `send_message`.
#[derive(Debug, Clone, Copy)]
pub struct SendSubagentMessage<'a> {
    /// Target lane identifier (parent, child, or peer in the same tree).
    pub recipient_lane_id: &'a Uuid7,
    /// Message text to deliver.
    pub message: &'a str,
}

/// Outcome of an admitted cross-lane subagent message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeliveredMessage {
    /// Minted inbox message `UUIDv7`.
    pub message_id: Uuid7,
    /// Target lane identifier.
    pub recipient_lane_id: Uuid7,
    /// Routing direction (`parent_to_child`, `child_to_parent`, `peer`).
    pub direction: SubagentMessageDirection,
    /// Whether an idle target lane was immediately marked ready.
    pub woke: bool,
    /// Count of armed `loops.timers` rows cancelled early by this delivery.
    pub cancelled_timers: i64,
}

#[derive(Debug, sqlx::FromRow)]
struct ResolvedRecipient {
    status: String,
    role_name: Option<String>,
    workspace_mode: Option<String>,
    root_thread_id: Uuid7,
    sender_is_ancestor: bool,
    recipient_is_ancestor: bool,
}

#[derive(Debug, sqlx::FromRow)]
struct DeliveryRow {
    found: bool,
    delivered: bool,
    woke: bool,
    cancelled_timers: i64,
}

impl Runs {
    /// Delivers a message from the caller's lane to another lane in the same
    /// conversation tree (parent, child, or peer), atomically cancelling
    /// matching armed timers and waking the recipient if idle.
    ///
    /// # Errors
    /// Refuses self-delivery (`400`), stale fences (`409`), unknown or cross-workspace recipients
    /// (`404`), cancelled targets (`409`), and datastore failures.
    pub async fn send_subagent_message(
        &self,
        standing: &Standing,
        request: SendSubagentMessage<'_>,
        guard: &WriteFence,
        now: Timestamp,
    ) -> Result<DeliveredMessage> {
        let mut connection = self.pool().acquire().await?;
        let mut tx = connection.begin().await.map_err(query(CONTEXT_MESSAGE))?;
        let (sender_lineage, recipient) =
            resolve_and_lock_message_lanes(&mut tx, standing, request.recipient_lane_id, guard)
                .await?;
        let direction = if recipient.sender_is_ancestor {
            SubagentMessageDirection::ParentToChild
        } else if recipient.recipient_is_ancestor {
            SubagentMessageDirection::ChildToParent
        } else {
            SubagentMessageDirection::Peer
        };
        let message_id = self.entropy().uuid7(now)?;
        let delivery = execute_message_delivery(
            &mut tx,
            standing,
            request,
            &sender_lineage,
            direction,
            &message_id,
        )
        .await?;
        tx.commit().await.map_err(query(CONTEXT_MESSAGE))?;

        producers::fleet::subagent::messaged(direction);
        afd_bus::wake::publish(&self.streams(), request.recipient_lane_id.clone()).await;
        self.publish_message_tail(
            standing,
            request.recipient_lane_id,
            &recipient,
            &sender_lineage,
            direction,
            delivery.woke,
        )
        .await;

        Ok(DeliveredMessage {
            message_id,
            recipient_lane_id: request.recipient_lane_id.clone(),
            direction,
            woke: delivery.woke,
            cancelled_timers: delivery.cancelled_timers,
        })
    }

    async fn publish_message_tail(
        &self,
        standing: &Standing,
        recipient_lane_id: &Uuid7,
        recipient: &ResolvedRecipient,
        sender_lineage: &LaneLineage,
        direction: SubagentMessageDirection,
        woke: bool,
    ) {
        let role = recipient
            .role_name
            .as_deref()
            .or(sender_lineage.role_name.as_deref())
            .unwrap_or("subagent");
        let workspace_mode = recipient
            .workspace_mode
            .as_deref()
            .or(sender_lineage.workspace_mode.as_deref())
            .unwrap_or("inherit");
        let status = if woke { "woken" } else { "delivered" };
        super::tail::publish_messaged(
            self,
            super::tail::SubagentEvent {
                fleet_id: &standing.fleet_id,
                turn_id: &standing.turn_id,
                parent_lane_id: &standing.lane_id,
                child_lane_id: recipient_lane_id,
                role,
                workspace_mode,
                status,
            },
            direction.as_str(),
        )
        .await;
    }
}

/// Locks the recipient (and sender) `loops.threads` rows in ascending `id` order
/// BEFORE checking `WriteFence` (`loops.runs FOR SHARE`) to preserve the global
/// `loops.threads -> loops.runs` lock DAG.
async fn resolve_and_lock_message_lanes(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    standing: &Standing,
    recipient_lane_id: &Uuid7,
    guard: &WriteFence,
) -> Result<(LaneLineage, ResolvedRecipient)> {
    let lock_ids = if recipient_lane_id == &standing.lane_id {
        vec![standing.lane_id.clone()]
    } else {
        vec![standing.lane_id.clone(), recipient_lane_id.clone()]
    };
    sqlx::query(sql::LOCK_LANES)
        .bind(&lock_ids)
        .bind(&standing.fleet_id)
        .bind(&standing.workspace_id)
        .execute(&mut **tx)
        .await
        .map_err(query(CONTEXT_MESSAGE))?;
    if !guard.holds(tx).await.map_err(query(CONTEXT_MESSAGE))? {
        return Err(stale_fence());
    }
    // Self-delivery masquerades as a peer wake and can keep a paid turn
    // answering itself forever. Reject it before minting a turn or touching timers.
    if recipient_lane_id == &standing.lane_id {
        return Err(SubagentRefusal::SelfMessage.into());
    }
    let sender_lineage: LaneLineage = sqlx::query_as(sql::LOAD_LANE_LINEAGE)
        .bind(&standing.lane_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(query(CONTEXT_MESSAGE))?
        .ok_or(SubagentRefusal::LaneNotFound)?;
    let recipient: ResolvedRecipient = sqlx::query_as(sql::RESOLVE_RECIPIENT)
        .bind(recipient_lane_id)
        .bind(&standing.fleet_id)
        .bind(&standing.workspace_id)
        .bind(&standing.lane_id)
        .fetch_optional(&mut **tx)
        .await
        .map_err(query(CONTEXT_MESSAGE))?
        .ok_or(SubagentRefusal::LaneNotFound)?;
    if recipient.root_thread_id != sender_lineage.root_thread_id {
        return Err(SubagentRefusal::LaneNotFound.into());
    }
    if recipient.status == af_core::lane::status::CANCELLED {
        return Err(SubagentRefusal::LaneCancelled.into());
    }
    Ok((sender_lineage, recipient))
}

async fn execute_message_delivery(
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    standing: &Standing,
    request: SendSubagentMessage<'_>,
    sender_lineage: &LaneLineage,
    direction: SubagentMessageDirection,
    message_id: &Uuid7,
) -> Result<DeliveryRow> {
    let actor = format!("subagent:{}", standing.lane_id);
    let payload = serde_json::json!({
        "message": request.message,
        "sender_lane_id": standing.lane_id.as_str(),
        "sender_role": sender_lineage.role_name.as_deref().unwrap_or("parent"),
        "direction": direction.as_str(),
    });
    let delivery: DeliveryRow = sqlx::query_as(sql::DELIVER_MESSAGE)
        .bind(request.recipient_lane_id)
        .bind(&standing.fleet_id)
        .bind(&standing.workspace_id)
        .bind(message_id)
        .bind(TurnKind::SubagentMsg.as_str())
        .bind(&actor)
        .bind(af_core::turn::status::RECEIVED)
        .bind(sqlx::types::Json(&payload))
        .bind(af_core::lane::status::CANCELLED)
        .bind(af_core::timer::cancel_condition::ANY)
        .bind(af_core::timer::cancel_condition::SENDER)
        .bind(&standing.lane_id)
        .bind(af_core::lane::status::IDLE)
        .bind(afd_turns::Producer::SubagentMessage.as_str())
        .fetch_one(&mut **tx)
        .await
        .map_err(query(CONTEXT_MESSAGE))?;
    if !delivery.found {
        return Err(SubagentRefusal::LaneNotFound.into());
    }
    if !delivery.delivered {
        return Err(SubagentRefusal::LaneCancelled.into());
    }
    Ok(delivery)
}
