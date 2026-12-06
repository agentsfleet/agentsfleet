//! The resolve statement itself, a connection's approval, and what a standing
//! answer still owes.
//!
//! Split from [`super`] at the 350-line cap. [`Inbox::resolve_by_connection`]
//! answers a connected integration's card as the workspace's connection. The
//! shared resolve runs the gate's statement; only when it wins no row does a
//! second read run, so a winner never pays for it. That read tells a gate
//! already answered, whose retry lands the answer turn the first call lost,
//! from one still unanswered: an archived fleet, or a grant a person revoked
//! under a connection's answer, both reported as `FleetArchived`.

use af_core::id::Uuid7;
use afd_api_wire::approval::status;

use super::super::row::{StoredLoss, StoredWin};
use super::super::{Inbox, Resolution, Resolved};
use super::{
    ANSWER_PRODUCER, CONTEXT_RESOLVE, Continues, GRANT_APPROVED, GRANT_REVOKED,
    KIND_INTEGRATION_GRANT,
};
use crate::decision::Decision;
use crate::{Result, error, sql};

impl Inbox {
    /// Resolves a connection-consented integration gate as approved, refusing
    /// under lock if a person has revoked the underlying grant in the meantime,
    /// and repairing any missing continuation turn on a retry after approval.
    ///
    /// Returns `true` when the gate is approved (either newly resolved or
    /// previously approved and now settled with its continuation turn), and
    /// `false` when the gate was left unanswered (grant revoked or fleet
    /// archived), denied, or missing.
    ///
    /// # Errors
    /// Reports a datastore or queue failure while resolving or continuing.
    pub async fn resolve_by_connection(&self, action: &str, by: &str, fleet: &str) -> Result<bool> {
        let resolution = self
            .resolve_inner(action, Decision::Approved, by, "", Some(fleet), true)
            .await?;
        Ok(match resolution {
            Resolution::Resolved(_) => true,
            Resolution::AlreadyResolved(resolved) => resolved.status == status::APPROVED,
            Resolution::FleetArchived | Resolution::NotFound => false,
        })
    }

    pub(super) async fn resolve_inner(
        &self,
        action: &str,
        outcome: Decision,
        by: &str,
        detail: &str,
        fleet: Option<&str>,
        forbid_revoked: bool,
    ) -> Result<Resolution> {
        let Ok(action) = Uuid7::parse(action) else {
            return Ok(Resolution::NotFound);
        };
        let Ok(scope) = fleet.map(Uuid7::parse).transpose() else {
            return Ok(Resolution::NotFound);
        };
        let (action, scope) = (&action, scope.as_ref());
        let mut connection = self.database.acquire().await?;

        let won = sqlx::query_as::<_, StoredWin>(sql::RESOLVE_GATE)
            .bind(outcome.as_str())
            .bind(detail)
            .bind(by)
            .bind(action)
            .bind(scope)
            .bind(status::APPROVED)
            .bind(GRANT_APPROVED)
            .bind(GRANT_REVOKED)
            .bind(KIND_INTEGRATION_GRANT)
            .bind(afd_state::FleetStatus::Archived.as_str())
            .bind(afd_api_wire::grant::grant_type::HOST)
            .bind(forbid_revoked)
            .fetch_optional(&mut *connection)
            .await
            .map_err(error::query(CONTEXT_RESOLVE))?;

        if let Some(row) = won {
            drop(connection);
            let resolved = self.won(row).await?;
            return Ok(Resolution::Resolved(resolved));
        }

        let existing = sqlx::query_as::<_, StoredLoss>(sql::SELECT_GATE_BY_ACTION)
            .bind(action)
            .bind(scope)
            .bind(afd_api_wire::grant::grant_type::HOST)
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

    /// What a gate answered before this call still owes, settled now.
    ///
    /// A retry is the one caller left to notice the first answer's turn
    /// never landed, so it lands the one the stored answer owes. The turn is
    /// keyed on the gate's action, so a retry never lands a second.
    ///
    /// # Errors
    /// Reports a ledger that would not answer, and an answer turn that would
    /// not land.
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

    /// The answer turn a waiting run is owed: the one the ledger already
    /// holds, or one landed now because the answer that won the row failed
    /// before it could.
    ///
    /// The ledger is read first so a settled gate costs one read and writes
    /// nothing. A turn that landed while its event row did not is left
    /// to the run, which writes that row on the same conflict arm.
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
            Some(admitted) => Ok(Some(admitted.id)),
            None => self
                .continue_from(resolved, turn_id, continues)
                .await
                .map(|(id, _)| id),
        }
    }
}
