//! Activation can commit its fleet transition and turn in one Postgres transaction.

pub(crate) mod insert;
mod verdict;

use crate::{Admitted, IncomingTurn, Result, Turns};
use af_core::{clock, id::Uuid7};
use sqlx::PgConnection;

/// An immutable turn whose external budget reads completed before taking locks.
#[derive(Debug)]
pub struct PreparedTurn<'a> {
    turn: IncomingTurn<'a>,
    row_id: Uuid7,
    estimate: u64,
}

impl Turns {
    /// Reads queue and deployment ceilings before a caller opens its transaction.
    ///
    /// # Errors
    /// Preserves capacity, entropy and datastore failures without recording acceptance.
    pub async fn prepare<'a>(&self, turn: IncomingTurn<'a>) -> Result<PreparedTurn<'a>> {
        let now = clock::now();
        Ok(PreparedTurn {
            turn,
            row_id: self.entropy.uuid7(now)?,
            estimate: self.deployment_estimate(now).await,
        })
    }

    /// Records the prepared turn on the caller's transaction, without queue I/O.
    ///
    /// The caller must commit before confirming acceptance. A rollback removes both
    /// the turn and its surrounding activation. `confirm` reads the saved
    /// producer identity and rings the wake subject after the commit.
    ///
    /// # Errors
    /// Preserves a failed statement, a fleet outside the caller's workspace,
    /// or the deployment ceiling's refusal.
    pub async fn stage(
        &self,
        connection: &mut PgConnection,
        prepared: PreparedTurn<'_>,
    ) -> Result<Admitted> {
        self.stage_on(connection, prepared, None).await
    }

    /// Records the prepared turn directly onto `lane_id` on the caller's
    /// transaction without touching the fleet's chat lane.
    ///
    /// # Errors
    /// Preserves a failed statement, a fleet outside the caller's workspace,
    /// or the deployment ceiling's refusal.
    pub async fn stage_for_lane(
        &self,
        connection: &mut PgConnection,
        prepared: PreparedTurn<'_>,
        lane_id: &Uuid7,
    ) -> Result<Admitted> {
        self.stage_on(connection, prepared, Some(lane_id)).await
    }

    async fn stage_on(
        &self,
        connection: &mut PgConnection,
        prepared: PreparedTurn<'_>,
        lane: Option<&Uuid7>,
    ) -> Result<Admitted> {
        let key = prepared.turn.key.as_option();
        let ledger = self
            .insert_on(
                connection,
                &prepared.row_id,
                &prepared.turn,
                key,
                &prepared.turn.payload_digest(),
                insert::Gates {
                    estimate: prepared.estimate,
                    runnable: None,
                    lane,
                },
            )
            .await?;
        if ledger.inserted {
            // A later rollback may overcount until the next sample. Counting
            // here keeps concurrent staged inserts from undercounting capacity.
            self.ceiling.admitted();
            ledger.cancelled_timers.log(&ledger.stored.fleet);
        }
        Ok(Admitted {
            replayed: !ledger.inserted,
            stored: ledger.stored,
        })
    }

    /// Stages an internal turn on `connection` without sampling the deployment
    /// backlog ceiling or locking `fleet.fleets`, avoiding lock-order inversions
    /// for callers that already hold `exec.attempts` or `fleet.durable_tasks`.
    ///
    /// Returns `true` when a new turn was inserted, or `false` when the
    /// `(producer, producer_key)` key already existed.
    ///
    /// # Errors
    /// Preserves entropy and datastore failures.
    pub async fn stage_without_fleet_lock(
        &self,
        connection: &mut PgConnection,
        turn: IncomingTurn<'_>,
    ) -> Result<bool> {
        let row_id = self.entropy.uuid7(clock::now())?;
        let (inserted, _id) = self
            .stage_internal_on(connection, &row_id, turn, None)
            .await?;
        Ok(inserted)
    }

    /// Stages a pre-prepared internal turn directly onto `lane_id` on
    /// `connection` without sampling `max_queued_turns` or locking
    /// `fleet.fleets`, returning the inserted or replayed turn identifier.
    ///
    /// # Errors
    /// Preserves datastore failures.
    pub async fn stage_prepared_for_lane_without_fleet_lock(
        &self,
        connection: &mut PgConnection,
        prepared: PreparedTurn<'_>,
        lane_id: &Uuid7,
    ) -> Result<Uuid7> {
        let (_inserted, resolved_id) = self
            .stage_internal_on(connection, &prepared.row_id, prepared.turn, Some(lane_id))
            .await?;
        Ok(resolved_id)
    }

    async fn stage_internal_on(
        &self,
        connection: &mut PgConnection,
        row_id: &Uuid7,
        turn: IncomingTurn<'_>,
        lane_id: Option<&Uuid7>,
    ) -> Result<(bool, Uuid7)> {
        let key = turn.key.as_option();
        let digest = turn.payload_digest();
        let reply = crate::admit::ReplyBinds::from(turn.reply);
        let row: (Option<Uuid7>, Option<Uuid7>, i64, i64) =
            sqlx::query_as(crate::sql::STAGE_WITHOUT_FLEET_LOCK)
                .bind(row_id)
                .bind(turn.fleet)
                .bind(turn.workspace)
                .bind(turn.producer.as_str())
                .bind(key)
                .bind(&digest)
                .bind(turn.actor)
                .bind(turn.event_type.as_str())
                .bind(af_core::turn::status::QUEUED)
                .bind(turn.request_json)
                .bind(reply.connector)
                .bind(reply.address)
                .bind(turn.sender_id)
                .bind(af_core::timer::cancel_condition::ANY)
                .bind(af_core::timer::cancel_condition::SENDER)
                .bind(lane_id)
                .fetch_one(&mut *connection)
                .await
                .map_err(crate::error::query(
                    "stage internal turn without fleet lock",
                ))?;
        let inserted = row.0.is_some();
        if inserted {
            self.ceiling.admitted();
            crate::admit::CancelledTimers::from_counts(row.2, row.3).log(turn.fleet);
        }
        let resolved_id = row.1.unwrap_or_else(|| row_id.clone());
        Ok((inserted, resolved_id))
    }
}
