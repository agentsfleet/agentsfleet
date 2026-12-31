//! Host and scope locking, placement checks and decision freezing for run issuance.

use af_core::id::Uuid7;
use af_wire::decision::DecisionAssignment;

use super::{Billed, CONTEXT_ISSUE, Refused};
use crate::error::{Result, query};
use crate::run::decision;
use crate::run::envelope::Acquired;
use crate::run::sql;
use crate::run::store::Runs;

/// Statement 1 of run issuance: acquires `identity.workspaces` (`FOR KEY SHARE`),
/// active `fleet.fleets` (`FOR KEY SHARE`), and `runner.runners` (`FOR UPDATE`) in
/// canonical lock order in one round-trip.
const LOCK_ISSUE_SCOPE_AND_HOST: &str = include_str!("sql/lock_issue_scope_and_host.sql");

impl Runs {
    /// Statement 1 of run issuance: locks `identity.workspaces` and active
    /// `fleet.fleets` (`FOR KEY SHARE`), then `runner.runners` (`FOR UPDATE`)
    /// in one statement, preserving `Refused::Scope` -> `Refused::HostUnproven`
    /// precedence without locking `runner.runners` when the fleet is gone.
    pub(super) async fn lock_issue_scope_and_host(
        &self,
        transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        acquired: &Acquired,
        runner_id: &Uuid7,
        work_tenant: &Uuid7,
    ) -> Result<core::result::Result<afd_runner::capacity::Held, Refused>> {
        let (digest, connection) = self.host_proof(runner_id);
        let row =
            sqlx::query_as::<_, afd_runner::capacity::OptionalHost>(LOCK_ISSUE_SCOPE_AND_HOST)
                .bind(&acquired.workspace_id)
                .bind(&acquired.fleet_id)
                .bind(sql::FLEET_STATUS_ACTIVE)
                .bind(runner_id)
                .bind(digest)
                .bind(connection)
                .bind(work_tenant)
                .bind(self.connected())
                .fetch_optional(&mut **transaction)
                .await
                .map_err(query(CONTEXT_ISSUE))?;
        let Some(row) = row else {
            return Ok(Err(Refused::Scope));
        };
        Ok(row.into_held().ok_or(Refused::HostUnproven))
    }

    pub(super) async fn validate_and_freeze(
        &self,
        transaction: &mut sqlx::Transaction<'_, sqlx::Postgres>,
        host: afd_runner::capacity::Held,
        runner_id: &Uuid7,
        billed: &Billed<'_>,
    ) -> Result<core::result::Result<Option<Box<DecisionAssignment>>, Refused>> {
        if let Err(refused) = self.permits_issue(host, runner_id, billed) {
            return Ok(Err(refused));
        }
        decision::freeze(
            transaction,
            runner_id,
            host.decision_selected(),
            self.unreadable_profiles(),
        )
        .await
    }

    /// Whether the locked host may take this run before the insert counts
    /// its workers and rechecks the assignment's deadline itself.
    fn permits_issue(
        &self,
        host: afd_runner::capacity::Held,
        runner_id: &Uuid7,
        billed: &Billed<'_>,
    ) -> core::result::Result<(), Refused> {
        if !host.can_assign() {
            return Err(Refused::HostClosed);
        }
        if self
            .stream_revision()
            .is_some_and(|revision| revision != host.run_version())
            || !self
                .ticket()
                .is_none_or(|ticket| ticket.permits_revision(host.run_version()))
        {
            return Err(Refused::ChoiceStale);
        }
        if let Some(refusal) = placement_refusal(host, billed) {
            afd_runner::capacity::refused_placement(runner_id, refusal);
            return Err(Refused::Placement);
        }
        Ok(())
    }
}

/// The placement a tenant's runner may not take: another tenant's work, or work
/// whose model key is the platform's. The assignment filters both; this is the check
/// under the host lock that a hole in that filter cannot pass.
fn placement_refusal(
    host: afd_runner::capacity::Held,
    billed: &Billed<'_>,
) -> Option<afd_runner::capacity::PlacementRefusal> {
    use afd_runner::capacity::PlacementRefusal;
    if !host.serves() {
        return Some(PlacementRefusal::ForeignTenant);
    }
    (host.tenant_owned() && billed.posture == afd_billing::rates::Posture::Platform.as_str())
        .then_some(PlacementRefusal::PlatformModel)
}
