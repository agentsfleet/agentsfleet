//! The beat: liveness up, assignment down, and the verdict reconciled between.
//!
//! One request, four writes, and only ONE of them may fail the reply. The
//! policy read is load-bearing — the reply IS the delivery channel for an
//! operator's assignment, so a host that gets a 200 with no policy would apply
//! nothing. Every write after it is best-effort: a verdict that does not land
//! is re-derived next beat, a self-test that does not land is re-run on ask,
//! and a liveness bump that does not land costs one interval of freshness. A
//! beat that failed on any of those would park real work over a blip.
//!
//! # Why the split is a function and not a comment
//!
//! Five error handlers that each log and carry on would leave "this write is
//! best-effort" a property a reader reconstructs from the shape of five
//! bodies. Here it is [`best_effort`] — one function, named, with the reason in
//! its documentation, and a call site that reads as a decision rather than as
//! an omission.

use af_core::error_code::{self, Coded as _, Logged};
use af_core::id::Uuid7;
use af_observability::producers;
use af_wire::runner::{
    CapabilityReport, HeartbeatRequest, HostFacts, ParkedFleets, SelftestReport,
};
use garde::{Valid, Validate as _};
use jiff::Timestamp;
use sqlx::{Executor as _, PgConnection};

use crate::bounds;
use crate::error::{Error, Result, runner_vanished};
use crate::policy::{AssignmentColumns, capability};
use crate::reconcile::{Verdict, reconcile};
use crate::spelling::render_list;
use crate::sql;
use crate::store::Runners;
use afd_db::statement::Bound;

/// The scoped events a best-effort write reports itself under.
const EVENT_SELFTEST_WRITE: &str = "selftest_persist_failed";
const EVENT_LIVENESS_WRITE: &str = "heartbeat_bump_failed";

/// A beat that carried nothing — the shape a body-less or unreadable heartbeat
/// resolves to.
///
/// A runner token must not be able to fail a liveness beat by sending nonsense,
/// so the caller substitutes this rather than refusing the request; the stored
/// report keeps reconciling and the host is told its liveness landed.
pub const NO_REPORT: HeartbeatRequest<'static> = HeartbeatRequest {
    capability_report: None,
    selftest: None,
    parked: ParkedFleets(Vec::new()),
    closing: false,
    host: HostFacts {
        cpu_count: None,
        memory_bytes: None,
        free_disk_bytes: None,
    },
};

/// What one beat resolved to, for the reply the host reads.
#[derive(Debug)]
pub struct Beat {
    /// The assignment as stored, for the caller to decode and echo.
    pub assignment: AssignmentColumns,
    /// The verdict this beat reconciled.
    pub verdict: Verdict,
    /// Whether an operator's self-test request is still outstanding.
    ///
    /// Suppressed on the beat that just reported one: the write cleared the
    /// ask, so echoing it back would tell the host to immediately re-run the
    /// probe it has this second finished.
    pub selftest_requested: bool,
    /// Fleets the beat listed as parked that the runner should let go of.
    pub release_parked: Vec<String>,
    /// Whether this beat cleared a degradation the row still held: the one
    /// moment work the issue refused on that row can be assigned.
    pub recovered: bool,
    /// Extended host-connection heartbeat deadline (`Some` for every connected heartbeat).
    pub heartbeat_expires_at: Option<Timestamp>,
    /// Reported active attempts that are cancelled, superseded, or no longer running.
    pub cancel_attempts: Vec<Uuid7>,
}

use crate::capacity::authority::{Decision, Refusal};
use policy::PolicyRow;

impl Runners {
    /// Records a beat and answers what the host must apply. `parked` is the
    /// beat's parked list as its handler proved it; `None` parks nothing. A
    /// beat whose `closing` is set clears every park the list leaves out at
    /// once, since a closing runner's list is final. `now` mints the
    /// transition event's identifier and dates the liveness gauge; every row
    /// this beat writes is stamped by the database.
    ///
    /// # Errors
    /// Reports a datastore that would not answer, a statement Postgres refused,
    /// a stored assignment this build cannot read, and — as its own kind — a
    /// token that authenticated against a row which has since been reaped.
    /// Nothing else fails a beat: see the module documentation for which writes
    /// are best-effort and why.
    pub async fn heartbeat(
        &self,
        runner: &Uuid7,
        beat: &HeartbeatRequest<'_>,
        parked: Option<&Valid<ParkedFleets<'_>>>,
        now: Timestamp,
    ) -> Result<Beat> {
        let mut connection = self.pool().acquire().await?;
        let row = match policy::read(&mut connection, runner, None).await? {
            Decision::Allowed(row) => row,
            Decision::Refused(_) => return Err(runner_vanished()),
        };
        match self
            .record_beat(&mut connection, runner, beat, parked, now, row, false)
            .await?
        {
            Decision::Allowed(beat) => Ok(beat),
            Decision::Refused(_) => Err(runner_vanished()),
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "internal beat pipeline shared by unconnected heartbeat and fallback renewal"
    )]
    async fn record_beat(
        &self,
        connection: &mut PgConnection,
        runner: &Uuid7,
        beat: &HeartbeatRequest<'_>,
        parked: Option<&Valid<ParkedFleets<'_>>>,
        now: Timestamp,
        row: PolicyRow,
        touch_only: bool,
    ) -> Result<Decision<Beat>> {
        let authority = row.authority.as_ref();
        let incoming = bounded_report(beat);
        let host = host::HostColumns::of(self.refused_facts(), runner, beat.host);
        let stored = capability(row.capability_report_json.as_deref());
        // Decoded before any write: a stored assignment outside its wire
        // enums fails the beat before its verdict or liveness is recorded.
        row.assignment.decode()?;
        let verdict = reconcile(incoming.or(stored.as_ref()));

        verdict::persist(
            connection,
            runner,
            authority,
            incoming,
            stored.as_ref(),
            &row.stored,
            verdict,
        )
        .await;
        // After the capability write, so a malformed verdict cannot cost the
        // beat its reconciliation.
        let reported =
            persist_selftest(connection, runner, authority, beat.selftest.as_ref()).await;
        let liveness = if touch_only {
            self.touch_liveness(connection, runner, authority).await
        } else {
            let valid = authority.is_some() && cordon::healthy(beat, incoming, verdict);
            self.bump_liveness(
                connection,
                runner,
                now,
                cordon::Health {
                    authority,
                    valid,
                    policy: &row.witness,
                    host,
                },
            )
            .await
        };
        if liveness.is_some_and(|result| !result.accepted) {
            return Ok(Decision::Refused(Refusal::Superseded));
        }
        let has_parked = liveness.is_none_or(|result| result.has_parked);
        let release_parked = self
            .reconcile_parks(connection, runner, parked, beat.closing, has_parked)
            .await;
        // The gauge's only input. Liveness is a Postgres row a collection
        // callback cannot read — it is a network round trip, and the SDK
        // collects on a thread that must not make one — so the beat that
        // writes the row publishes the same instant for the gauge to serve.
        producers::fleet::runner::seen(runner.as_str(), now);

        Ok(Decision::Allowed(Beat {
            selftest_requested: row.selftest_requested && !reported,
            release_parked,
            assignment: row.assignment,
            verdict,
            recovered: row.stored.cleared_by(verdict),
            heartbeat_expires_at: None,
            cancel_attempts: Vec::new(),
        }))
    }

    async fn reconcile_parks(
        &self,
        connection: &mut PgConnection,
        runner: &Uuid7,
        parked: Option<&Valid<ParkedFleets<'_>>>,
        closing: bool,
        has_parked: bool,
    ) -> Vec<String> {
        let skip_parks = !has_parked && parked.is_none_or(|list| parked::fleets(list).is_empty());
        if skip_parks {
            Vec::new()
        } else {
            parked::reconcile(
                connection,
                runner,
                parked,
                closing,
                self.heartbeat_interval(),
            )
            .await
        }
    }

    /// Draws the identifier a transition event is written under.
    fn event_id(&self, now: Timestamp) -> Result<Uuid7> {
        Ok(self.entropy().uuid7(now)?)
    }
}

/// Stores a reported verdict, and answers whether anything was written.
///
/// Silent on a malformed verdict, exactly like the capability report: a runner
/// token must not be able to fail a liveness beat by sending nonsense.
async fn persist_selftest(
    connection: &mut PgConnection,
    runner: &Uuid7,
    authority: Option<&crate::capacity::authority::Authority>,
    reported: Option<&SelftestReport<'_>>,
) -> bool {
    let Some(report) = reported else {
        return false;
    };
    if let Err(rejection) = bounds::accept(report) {
        refuse_selftest(runner, &rejection);
        return false;
    }

    let checks_json = render_list(&report.checks);
    let write = sqlx::query(sql::runner::UPDATE_RUNNER_SELFTEST)
        .bind(runner)
        .bind(checks_json)
        .bind(report.sandbox_tier.as_ref())
        .bind(report.network_policy.as_ref())
        .bind(authority.map(|owner| owner.digest().as_str()))
        .bind(authority.map(crate::capacity::authority::Authority::connection))
        .bind(sql::RUNNER_STATUS_ACTIVE);
    best_effort(write, connection, EVENT_SELFTEST_WRITE, runner).await
}

/// Logs a verdict the bounds refused; the beat still counts as liveness.
///
/// The refusal's own sentence, never its rendering: the code is the line's
/// `error_code` field already.
fn refuse_selftest(runner: &Uuid7, rejection: &Error) {
    let code = error_code::INVALID_REQUEST.as_str();
    let id = runner.as_str();
    let reason = rejection.detail();
    {
        let (error_code, runner_id, event, message) = (
            &code,
            &id,
            &"selftest_verdict_refused",
            format_args!("self-test verdict refused; the beat still counts as liveness"),
        );
        tracing::warn!(message, error_code, runner_id, reason, event);
    };
}

/// Runs a write whose failure must not fail the beat, and says whether it
/// landed.
///
/// The single place the best-effort rule is expressed. Every caller of it is a
/// write the next beat re-derives, so a failure is logged at `warn` — visible
/// to an operator watching one host, invisible to the reply.
async fn best_effort(
    statement: Bound<'_>,
    connection: &mut PgConnection,
    event: &'static str,
    runner: &Uuid7,
) -> bool {
    match connection.execute(statement).await {
        Ok(_landed) => true,
        Err(error) => {
            let code = error_code::INTERNAL_DB_QUERY.as_str();
            let id = runner.as_str();
            let reason = error.to_string();
            tracing::warn!(error_code = code, runner_id = id, reason, event);
            false
        }
    }
}

/// The capability report a beat carries, when it is within the bounds its
/// wire type declares.
///
/// A report past them is not a report: the same lenient answer as an
/// unreadable body, so the stored one keeps reconciling and the beat lands.
fn bounded_report<'b, 'a>(beat: &'b HeartbeatRequest<'a>) -> Option<&'b CapabilityReport<'a>> {
    beat.capability_report
        .as_ref()
        .filter(|report| report.validate().is_ok())
}

/// Reports a best-effort step that could not even be attempted.
fn report(event: &'static str, runner: &Uuid7, error: &Error) {
    let error_code = error_code::INTERNAL_OPERATION_FAILED.as_str();
    let runner_id = runner.as_str();
    let Logged {
        error_code: cause_error_code,
        reason,
    } = error.logged();
    tracing::warn!(error_code, cause_error_code, runner_id, reason, event);
}

mod connection;
mod cordon;
mod host;
pub mod parked;
pub(crate) use host::RefusedFacts;
mod policy;
mod renew;
mod verdict;

#[cfg(test)]
mod tests;
