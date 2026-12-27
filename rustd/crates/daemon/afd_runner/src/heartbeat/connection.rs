//! Connected host-connection heartbeats and ownership rechecks.

use af_core::id::Uuid7;
use af_wire::runner::{HeartbeatRequest, ParkedFleets};
use garde::Valid;
use jiff::Timestamp;

use super::{Beat, policy, renew::RenewInput};
use crate::capacity::authority::{Authority, Decision};
use crate::error::Result;
use crate::policy::capability;
use crate::reconcile::reconcile;
use crate::store::Runners;

impl Runners {
    /// Record liveness and extend the host-connection heartbeat in one atomic
    /// statement without mutating attempt or lane rows.
    ///
    /// # Errors
    /// Preserves database failures; changed credentials and owners are explicit refusals.
    pub async fn renew_connection(
        &self,
        authority: &Authority,
        beat: &HeartbeatRequest<'_>,
        parked: Option<&Valid<ParkedFleets<'_>>>,
        active_attempts: &[Uuid7],
        now: Timestamp,
    ) -> Result<Decision<Beat>> {
        self.renew_folded(&RenewInput {
            authority,
            beat,
            parked,
            active_attempts,
            now,
        })
        .await
    }

    /// Record liveness only after the same policy read proves this physical owner.
    ///
    /// # Errors
    /// Preserves database failures; changed credentials and owners are explicit refusals.
    pub async fn heartbeat_connected(
        &self,
        authority: &Authority,
        beat: &HeartbeatRequest<'_>,
        parked: Option<&Valid<ParkedFleets<'_>>>,
        now: Timestamp,
    ) -> Result<Decision<Beat>> {
        self.renew_connection(authority, beat, parked, &[], now)
            .await
    }

    /// Recheck ownership and policy without pretending that a silent host sent a heartbeat.
    ///
    /// # Errors
    /// Preserves database failures; callers keep their previous confirmed deadlines.
    pub async fn recheck_connection(&self, authority: &Authority) -> Result<Decision<Beat>> {
        let row = match policy::read(
            &mut *self.pool().acquire().await?,
            authority.runner(),
            Some(authority),
        )
        .await?
        {
            Decision::Allowed(row) => row,
            Decision::Refused(refusal) => return Ok(Decision::Refused(refusal)),
        };
        let report = capability(row.capability_report_json.as_deref());
        // A stored assignment outside its wire enums fails here, before a
        // verdict is answered for it.
        row.assignment.decode()?;
        let verdict = reconcile(report.as_ref());
        Ok(Decision::Allowed(Beat {
            assignment: row.assignment,
            verdict,
            selftest_requested: row.selftest_requested,
            release_parked: Vec::new(),
            recovered: false,
            heartbeat_expires_at: None,
            cancel_attempts: Vec::new(),
        }))
    }
}
