//! Checks `fleet.access_restrictions` and raises at most one restore card.

use super::{CONTEXT_REQUEST, RESTORE_DECISION_WINDOW, Requested, Wanted};
use crate::{Result, error, restriction::AccessRestrictions, restriction_sql};
use af_core::id::Uuid7;
use afd_api_wire::approval::GATE_TYPE_ACCESS_RESTORE;
use jiff::Timestamp;
use sqlx::PgConnection;

#[derive(Debug, sqlx::FromRow)]
pub(super) struct RequestRow {
    pub(super) restriction_id: Option<Uuid7>,
    pub(super) raised: Option<Uuid7>,
    pub(super) action: Option<Uuid7>,
    pub(super) open: Option<Uuid7>,
}

impl RequestRow {
    pub(super) fn outcome(self) -> Requested {
        let Some(restriction) = self.restriction_id else {
            return Requested::Covered;
        };
        match (self.raised, self.action, self.open) {
            (Some(gate), Some(action), _) => Requested::Raised {
                restriction,
                gate,
                action,
            },
            (None, _, open) | (Some(_), None, open) => Requested::Pending {
                restriction,
                gate: open,
            },
        }
    }
}

impl AccessRestrictions {
    pub(super) async fn request_restore_on(
        &self,
        connection: &mut PgConnection,
        workspace: &Uuid7,
        fleet: &Uuid7,
        wanted: &Wanted<'_>,
        now: Timestamp,
    ) -> Result<Requested> {
        let gate_id = self.mint(now)?;
        let action_id = self.mint(now)?;
        let (proposal, radius) = wanted.kind.card(wanted.name);
        let call = wanted
            .call
            .and_then(|(run, number)| i64::try_from(number).ok().map(|number| (run, number)));
        let asked = sqlx::query_as::<_, RequestRow>(restriction_sql::REQUEST_RESTORE)
            .bind(fleet)
            .bind(wanted.kind.namespace())
            .bind(wanted.name)
            .bind(&gate_id)
            .bind(workspace)
            .bind(&action_id)
            .bind(wanted.turn)
            .bind(GATE_TYPE_ACCESS_RESTORE)
            .bind(proposal)
            .bind(wanted.evidence())
            .bind(radius)
            .bind(RESTORE_DECISION_WINDOW)
            .bind(afd_api_wire::approval::status::PENDING)
            .bind(call.map(|(run, _)| run))
            .bind(call.map(|(_, number)| number))
            .fetch_one(&mut *connection)
            .await
            .map_err(error::query(CONTEXT_REQUEST))?;
        Ok(asked.outcome())
    }
}
