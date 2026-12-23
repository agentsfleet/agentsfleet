//! The resolve statement itself and what a standing answer still owes.

use af_core::id::Uuid7;
use afd_api_wire::approval::{GATE_TYPE_ACCESS_RESTORE, status};
use sqlx::Acquire as _;

use super::super::row::{StoredLoss, StoredWin};
use super::super::{Inbox, Resolution, Resolved};
use super::{ANSWER_PRODUCER, CONTEXT_RESOLVE, Continues};
use crate::decision::Decision;
use crate::{Result, error, sql};

impl Inbox {
    pub(super) async fn resolve_inner(
        &self,
        action: &str,
        outcome: Decision,
        by: &str,
        detail: &str,
        fleet: Option<&str>,
    ) -> Result<Resolution> {
        let Ok(action) = Uuid7::parse(action) else {
            return Ok(Resolution::NotFound);
        };
        let Ok(scope) = fleet.map(Uuid7::parse).transpose() else {
            return Ok(Resolution::NotFound);
        };
        let (action, scope) = (&action, scope.as_ref());
        let mut connection = self.database.acquire().await?;
        let mut tx = connection
            .begin()
            .await
            .map_err(error::query(CONTEXT_RESOLVE))?;
        let _locked: bool = sqlx::query_scalar(sql::LOCK_GATE_FLEET_THREAD)
            .bind(action)
            .bind(scope)
            .fetch_one(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_RESOLVE))?;

        let won = sqlx::query_as::<_, StoredWin>(sql::RESOLVE_GATE)
            .bind(outcome.as_str())
            .bind(detail)
            .bind(by)
            .bind(action)
            .bind(scope)
            .bind(status::APPROVED)
            .bind(GATE_TYPE_ACCESS_RESTORE)
            .bind(afd_state::FleetStatus::Archived.as_str())
            .fetch_optional(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_RESOLVE))?;
        tx.commit().await.map_err(error::query(CONTEXT_RESOLVE))?;

        if let Some(row) = won {
            drop(connection);
            let resolved = self.won(row).await?;
            return Ok(Resolution::Resolved(resolved));
        }

        let existing = sqlx::query_as::<_, StoredLoss>(sql::SELECT_GATE_BY_ACTION)
            .bind(action)
            .bind(scope)
            .fetch_optional(&mut *connection)
            .await
            .map_err(error::query(CONTEXT_RESOLVE))?;

        drop(connection);
        Ok(match existing {
            Some(row) if row.unanswered => Resolution::FleetArchived,
            Some(row) => Resolution::AlreadyResolved(self.stood(row.resolution.into()).await?),
            None => Resolution::NotFound,
        })
    }

    pub(super) async fn stood(&self, mut resolved: Resolved) -> Result<Resolved> {
        if let Some(continues) = Continues::of(&resolved.status, &resolved.gate_type)
            && let Some(turn_id) = resolved.turn_id.clone()
        {
            resolved.continuation_turn_id = self
                .owed_continuation(&resolved, &turn_id, continues)
                .await?;
        }
        Ok(resolved)
    }

    async fn owed_continuation(
        &self,
        resolved: &Resolved,
        turn_id: &Uuid7,
        continues: Continues,
    ) -> Result<Option<Uuid7>> {
        let landed = self
            .turns
            .find_repeated(ANSWER_PRODUCER, resolved.action_id.as_str())
            .await?;
        match landed {
            Some(admitted) if admitted.fleet == resolved.fleet_id => Ok(Some(admitted.id)),
            Some(_) | None => self
                .continue_from(resolved, turn_id, continues)
                .await
                .map(|(id, _)| id),
        }
    }
}
