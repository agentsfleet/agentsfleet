//! Resolving a gate decides its waiting turn's admission in the same transaction.

use af_core::id::Uuid7;
use afd_api_wire::approval::{GATE_TYPE_ACCESS_RESTORE, status};

use super::super::row::{StoredLoss, StoredWin};
use super::super::{Inbox, Resolution, Resolved};
use super::{ANSWER_PRODUCER, CONTEXT_RESOLVE, Continues};
use crate::decision::Decision;
use crate::{Result, error, sql};

enum Scope<'a> {
    Action {
        action: &'a Uuid7,
        fleet: Option<&'a Uuid7>,
    },
    Restore {
        workspace: &'a Uuid7,
        fleet: &'a Uuid7,
    },
}

#[derive(sqlx::FromRow)]
struct ResolvedAction {
    #[sqlx(flatten)]
    winner: StoredWin,
    gate_conflict: bool,
    turn_conflict: bool,
}

impl ResolvedAction {
    // A denied question resumes nothing. Every decision that does resume a
    // run has just one continuation key, even when several cards moved.
    fn into_winner(self) -> Result<StoredWin> {
        let row = &self.winner.resolution;
        if self.gate_conflict
            || (self.turn_conflict && Continues::of(&row.status, &row.approval_type).is_some())
        {
            return Err(error::ErrorKind::ContinuationConflict.into());
        }
        Ok(self.winner)
    }
}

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
        let slot = self.continuation_slot().await?;
        let mut tx = sqlx::Transaction::begin(self.database.acquire().await?, None)
            .await
            .map_err(error::query(CONTEXT_RESOLVE))?;
        let locked = Self::lock_resolution(
            &mut tx,
            Scope::Action {
                action,
                fleet: scope,
            },
        )
        .await?;
        if locked
            && let Some(rows) = sqlx::query_as::<_, ResolvedAction>(sql::RESOLVE_GATE)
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
                .map_err(error::query(CONTEXT_RESOLVE))?
        {
            let row = rows.into_winner()?;
            let resolved = self.commit_resolution(tx, row, slot).await?;
            return Ok(Resolution::Resolved(resolved));
        }

        let existing = sqlx::query_as::<_, StoredLoss>(sql::SELECT_GATE_BY_ACTION)
            .bind(action)
            .bind(scope)
            .fetch_optional(&mut *tx)
            .await
            .map_err(error::query(CONTEXT_RESOLVE))?;
        tx.commit().await.map_err(error::query(CONTEXT_RESOLVE))?;

        Ok(match existing {
            Some(row) if row.unanswered => Resolution::FleetArchived,
            Some(row) => Resolution::AlreadyResolved(self.stood(row.resolution.into()).await?),
            None => Resolution::NotFound,
        })
    }

    /// An action identifies its asking lane. Direct access restoration can
    /// resolve a card raised concurrently, so it locks the scoped fleet's lanes.
    pub(crate) async fn lock_restore(
        connection: &mut sqlx::PgConnection,
        workspace: &Uuid7,
        fleet: &Uuid7,
    ) -> Result<bool> {
        Self::lock_resolution(connection, Scope::Restore { workspace, fleet }).await
    }

    async fn lock_resolution(
        connection: &mut sqlx::PgConnection,
        scope: Scope<'_>,
    ) -> Result<bool> {
        let (action, fleet, workspace) = match scope {
            Scope::Action { action, fleet } => (Some(action), fleet, None),
            Scope::Restore { workspace, fleet } => (None, Some(fleet), Some(workspace)),
        };
        sqlx::query_scalar(sql::LOCK_GATE_FLEET_THREAD)
            .bind(action)
            .bind(fleet)
            .bind(workspace)
            .fetch_one(connection)
            .await
            .map_err(error::query(CONTEXT_RESOLVE))
    }

    /// A replay only reads the winner. A missing historical receipt cannot
    /// authorize new work against a later wait.
    async fn stood(&self, mut resolved: Resolved) -> Result<Resolved> {
        if Continues::of(&resolved.status, &resolved.gate_type).is_some()
            && resolved.turn_id.is_some()
        {
            resolved.continuation_turn_id = self
                .turns
                .find_repeated(ANSWER_PRODUCER, resolved.action_id.as_str())
                .await?
                .filter(|turn| turn.fleet == resolved.fleet_id)
                .map(|turn| turn.id);
        }
        Ok(resolved)
    }
}
