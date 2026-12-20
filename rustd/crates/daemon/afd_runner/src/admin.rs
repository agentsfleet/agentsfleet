//! Operator-driven administrative state changes for runners.

use af_core::id::Uuid7;
use afd_api_wire::admin::{AdminState, RunnerAdminAction};
use jiff::Timestamp;

use crate::error::{
    Result, admin_state_malformed, query, rejected, runner_not_found, runner_not_revoked,
    runner_still_running, selftest_refused,
};
use crate::scope::RunnerScope;
use crate::sql;
use crate::store::Runners;

const CONTEXT_TRANSITION: &str = "runner status transition";
const CONTEXT_SELFTEST: &str = "runner self-test request";
const CONTEXT_DELETE: &str = "runner record retirement";
const DETAIL_ACTION_REQUIRED: &str = "runner action does not change status";
const DETAIL_REVOKED_TERMINAL: &str =
    "revoked runners cannot transition back to cordoned or draining";

/// What a recorded self-test ask needs to echo over HTTP.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelftestRequested {
    /// The status retained by the runner.
    status: AdminState,
    /// The request instant stored on the row.
    requested_at: Timestamp,
}

impl SelftestRequested {
    /// The runner status retained by the request.
    #[must_use]
    pub const fn status(self) -> AdminState {
        self.status
    }

    /// The request instant stored on the row.
    #[must_use]
    pub const fn requested_at(self) -> Timestamp {
        self.requested_at
    }
}

/// [`sql::runner_admin::TRANSITION_RUNNER_STATUS`]'s row.
#[derive(Debug, sqlx::FromRow)]
struct Transitioned {
    from_status: String,
    changed: bool,
}

/// [`sql::runner_admin::DELETE_RUNNER_IF_IN_STATE`]'s row.
#[derive(Debug, sqlx::FromRow)]
struct Retired {
    changed: bool,
    revoked: bool,
    held: bool,
}

/// [`sql::runner_admin::PATCH_RUNNER_SELFTEST_REQUEST`]'s row: the status the
/// lock read, and the stamp the update wrote when the guard let it.
#[derive(Debug, sqlx::FromRow)]
struct Requested {
    status: String,
    requested_at: Option<jiff_sqlx::Timestamp>,
}

impl Runners {
    pub(super) fn admin_event_id(&self, now: Timestamp) -> Result<Uuid7> {
        Ok(self.entropy().uuid7(now)?)
    }
}

impl RunnerScope<'_> {
    /// Applies an operator action and appends the corresponding event.
    ///
    /// Repeating the current target is successful and writes nothing. A
    /// revoked runner may only be revoked again; the terminal guard is inside
    /// the same locked statement as the write, so concurrent requests cannot
    /// reopen it. `now` mints the event's identifier; the database stamps it.
    ///
    /// # Errors
    /// Returns a typed refusal for a missing runner, a malformed stored status,
    /// an illegal transition, or an unavailable datastore.
    pub async fn transition(
        &self,
        runner: &Uuid7,
        action: RunnerAdminAction,
        actor_id: &str,
        now: Timestamp,
    ) -> Result<AdminState> {
        let (target, event, from) =
            transition(action).ok_or_else(|| rejected(DETAIL_ACTION_REQUIRED))?;
        let event_id = self.runners.admin_event_id(now)?;
        let mut connection = self.runners.pool().acquire().await?;
        let row = sqlx::query_as::<_, Transitioned>(sql::runner_admin::TRANSITION_RUNNER_STATUS)
            .bind(runner)
            .bind(state_wire(target))
            .bind(target == AdminState::Revoked)
            .bind(state_wire(AdminState::Revoked))
            .bind(event_id)
            .bind(event)
            .bind(sql::meta::FROM_STATUS)
            .bind(sql::meta::TO_STATUS)
            .bind(sql::meta::ACTOR_ID)
            .bind(actor_id)
            .bind(self.owner.tenant())
            .bind(self.owner.platform())
            .bind(from.map(|states| {
                states
                    .iter()
                    .map(|state| state_wire(*state))
                    .collect::<Vec<_>>()
            }))
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_TRANSITION))?
            .ok_or_else(runner_not_found)?;
        transition_result(&row, target)
    }

    /// Retires a revoked runner's record.
    ///
    /// The destructive step is the revoke; this deletes a row the revoke has
    /// already made inert, so a runner still in service is refused rather
    /// than escalated. The terminal-state check and the delete are one
    /// statement, so a concurrent revoke cannot fall between them.
    ///
    /// # Errors
    /// Returns a typed refusal for a missing runner, a runner not yet revoked,
    /// a runner still holding an active run, or an unavailable datastore.
    pub async fn delete_revoked(&self, runner: &Uuid7) -> Result<()> {
        let mut connection = self.runners.pool().acquire().await?;
        let row = sqlx::query_as::<_, Retired>(sql::runner_admin::DELETE_RUNNER_IF_IN_STATE)
            .bind(runner)
            .bind(state_wire(AdminState::Revoked))
            .bind(sql::RUN_STATUS_ACTIVE)
            .bind(self.owner.tenant())
            .bind(self.owner.platform())
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_DELETE))?
            .ok_or_else(runner_not_found)?;
        match (row.changed, row.revoked, row.held) {
            (true, _, _) => Ok(()),
            (false, true, true) => Err(runner_still_running()),
            (false, false, _) | (false, true, false) => Err(runner_not_revoked()),
        }
    }

    /// Records a self-test request for collection on the next heartbeat.
    ///
    /// The database stamps the request, and the stamp it wrote is the one the
    /// reply echoes.
    ///
    /// # Errors
    /// Returns the dedicated conflict for a revoked runner, not-found for a
    /// missing runner, or the canonical datastore failures.
    pub async fn request_selftest(&self, runner: &Uuid7) -> Result<SelftestRequested> {
        let mut connection = self.runners.pool().acquire().await?;
        let row = sqlx::query_as::<_, Requested>(sql::runner_admin::PATCH_RUNNER_SELFTEST_REQUEST)
            .bind(runner)
            .bind(state_wire(AdminState::Revoked))
            .bind(self.owner.tenant())
            .bind(self.owner.platform())
            .fetch_optional(&mut *connection)
            .await
            .map_err(query(CONTEXT_SELFTEST))?
            .ok_or_else(runner_not_found)?;
        let status = stored_state(&row.status)?;
        let requested_at = row.requested_at.ok_or_else(selftest_refused)?;
        Ok(SelftestRequested {
            status,
            requested_at: requested_at.to_jiff(),
        })
    }
}

fn transition_result(row: &Transitioned, target: AdminState) -> Result<AdminState> {
    let state = stored_state(&row.from_status)?;
    if !row.changed && state == AdminState::Revoked && target != AdminState::Revoked {
        return Err(rejected(DETAIL_REVOKED_TERMINAL));
    }
    // An action its from-state guard skipped leaves the runner where it was,
    // and the caller is told that state rather than the one it asked for.
    Ok(if row.changed { target } else { state })
}

/// A stored status as the variant it spells, or the malformed-status refusal.
pub(crate) fn stored_state(raw: &str) -> Result<AdminState> {
    af_core::spelling::from_spelling(raw).ok_or_else(admin_state_malformed)
}

/// The target state for a mutation action; self-test is not a transition.
#[must_use]
pub const fn target(action: RunnerAdminAction) -> Option<AdminState> {
    match transition(action) {
        Some((state, _event, _from)) => Some(state),
        None => None,
    }
}

/// The state an operator action moves a runner to, the event it appends, and
/// the states it may move from (`None`: any state but revoked).
///
/// One table for all three, keyed on the action. `uncordon` and `undrain` lift
/// only their own state, so neither can revive a revoked runner or end a drain
/// it was not asked to.
type Transition = (AdminState, &'static str, Option<&'static [AdminState]>);
const fn transition(action: RunnerAdminAction) -> Option<Transition> {
    match action {
        RunnerAdminAction::Cordon => Some((AdminState::Cordoned, "runner_cordoned", None)),
        RunnerAdminAction::Uncordon => Some((
            AdminState::Active,
            crate::cordon::LIFTED,
            Some(&[AdminState::Cordoned]),
        )),
        RunnerAdminAction::Drain => Some((AdminState::Draining, "runner_draining", None)),
        RunnerAdminAction::Undrain => Some((
            AdminState::Active,
            "runner_undrained",
            Some(&[AdminState::Draining, AdminState::Drained]),
        )),
        RunnerAdminAction::Revoke => Some((AdminState::Revoked, "runner_revoked", None)),
        RunnerAdminAction::Rotate | RunnerAdminAction::SelfTest => None,
    }
}

/// The stored spelling of `state`, which every statement guarding on it binds.
pub(crate) const fn state_wire(state: AdminState) -> &'static str {
    match state {
        AdminState::Active => "active",
        AdminState::Cordoned => "cordoned",
        AdminState::Draining => "draining",
        AdminState::Drained => "drained",
        AdminState::Revoked => "revoked",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use afd_api_wire::admin::RunnerEventType;

    #[test]
    fn actions_name_only_real_state_transitions() {
        assert_eq!(
            target(RunnerAdminAction::Cordon),
            Some(AdminState::Cordoned)
        );
        assert_eq!(
            target(RunnerAdminAction::Uncordon),
            Some(AdminState::Active)
        );
        assert_eq!(target(RunnerAdminAction::Drain), Some(AdminState::Draining));
        assert_eq!(target(RunnerAdminAction::Undrain), Some(AdminState::Active));
        assert_eq!(target(RunnerAdminAction::Revoke), Some(AdminState::Revoked));
        assert_eq!(target(RunnerAdminAction::Rotate), None);
        assert_eq!(target(RunnerAdminAction::SelfTest), None);
    }

    /// Each transition's event is the history tag the operator plane filters
    /// on, so a spelling drift writes rows no filter can find.
    #[test]
    fn each_transition_appends_the_event_its_history_filter_names() {
        for (action, tag) in [
            (RunnerAdminAction::Cordon, RunnerEventType::RunnerCordoned),
            (
                RunnerAdminAction::Uncordon,
                RunnerEventType::RunnerUncordoned,
            ),
            (RunnerAdminAction::Drain, RunnerEventType::RunnerDraining),
            (RunnerAdminAction::Undrain, RunnerEventType::RunnerUndrained),
            (RunnerAdminAction::Revoke, RunnerEventType::RunnerRevoked),
        ] {
            let parsed = transition(action).and_then(|(_state, event, _from)| {
                serde_json::from_value::<RunnerEventType>(serde_json::Value::from(event)).ok()
            });
            assert_eq!(parsed, Some(tag), "{action:?}");
        }
    }

    #[test]
    fn stored_spellings_round_trip_through_the_wire_enum() {
        for state in [
            AdminState::Active,
            AdminState::Cordoned,
            AdminState::Draining,
            AdminState::Drained,
            AdminState::Revoked,
        ] {
            assert_eq!(
                af_core::spelling::from_spelling(state_wire(state)),
                Some(state)
            );
        }
    }
}
