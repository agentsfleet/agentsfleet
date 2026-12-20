//! What a beat changed about a runner's verdict: the write, and the line an
//! operator reads when it moved.

use af_core::error_code;
use af_core::id::Uuid7;
use af_wire::runner::CapabilityReport;
use sqlx::PgConnection;

use super::best_effort;
use crate::capacity::authority::Authority;
use crate::policy::StoredVerdict;
use crate::reconcile::Verdict;
use crate::spelling::render_object;
use crate::sql;

/// The scoped event a verdict write that did not land is logged under.
const EVENT_VERDICT_WRITE: &str = "verdict_persist_failed";

/// Writes what this beat changed about the verdict.
///
/// A fresh report lands with its verdict unless the row already holds that report
/// under that verdict; otherwise only a MOVED verdict writes, and the statement's own guard makes a steady state write nothing at
/// all. The `differs_from` check ahead of it saves the round trip that guard
/// would otherwise cost on every beat of every idle host.
pub(super) async fn persist(
    connection: &mut PgConnection,
    runner: &Uuid7,
    authority: Option<&Authority>,
    incoming: Option<&CapabilityReport<'_>>,
    reported: Option<&CapabilityReport<'_>>,
    stored: &StoredVerdict,
    verdict: Verdict,
) {
    // A report the row already holds, under a verdict it already says, writes nothing:
    // a steady host's beat touches only its liveness.
    let unchanged = incoming.is_some() && incoming == reported && !stored.differs_from(verdict);
    let token_hash = authority.map(|owner| owner.digest().as_str());
    let conn_id = authority.map(Authority::connection);
    match incoming {
        Some(_) if unchanged => {}
        Some(report) => {
            let report_json = render_object(report);
            let write = sqlx::query(sql::runner::UPDATE_RUNNER_CAPABILITY_AND_VERDICT)
                .bind(runner)
                .bind(report_json)
                .bind(verdict.reason())
                .bind(token_hash)
                .bind(conn_id)
                .bind(sql::RUNNER_STATUS_ACTIVE);
            best_effort(write, connection, EVENT_VERDICT_WRITE, runner).await;
        }
        None if stored.differs_from(verdict) => {
            let write = sqlx::query(sql::runner::UPDATE_RUNNER_VERDICT)
                .bind(runner)
                .bind(verdict.reason())
                .bind(token_hash)
                .bind(conn_id)
                .bind(sql::RUNNER_STATUS_ACTIVE);
            best_effort(write, connection, EVENT_VERDICT_WRITE, runner).await;
        }
        // The stored verdict already says this; a beat that changes nothing
        // writes nothing.
        None => {}
    }
    announce(runner, stored, verdict);
}

/// Says a verdict CHANGED, and only when it changed.
///
/// A degradation is an operator event — a host that will not take work — so it
/// is `warn` on the transition and silent on every beat after it. Logging the
/// state rather than the transition would put one line per host per ten seconds
/// into the log and hide the moment it happened.
fn announce(runner: &Uuid7, stored: &StoredVerdict, verdict: Verdict) {
    let id = runner.as_str();
    match (stored.is_degraded(), verdict.reason()) {
        (false, Some(reason)) => {
            let code = error_code::INTERNAL_OPERATION_FAILED.as_str();
            {
                let (error_code, runner_id, event, message) = (
                    &code,
                    &id,
                    &"runner_degraded",
                    format_args!(
                        "runner degraded — it will not be assigned work until this is fixed"
                    ),
                );
                tracing::warn!(message, error_code, runner_id, reason, event);
            };
        }
        (true, None) => tracing::debug!(runner_id = id, event = "runner_recovered"),
        _steady => {}
    }
}
