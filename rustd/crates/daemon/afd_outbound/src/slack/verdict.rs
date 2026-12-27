//! What a Slack answer is worth: the verdict a status and a body earn, and the
//! line a failure is logged as.
//!
//! Split from [`super`], which holds the poster, so the vendor call and the
//! classification of its answer read apart. Nothing here makes a request.

use crate::delivery::Outgoing;
use afd_app::slack::Destination;

use super::{
    Accepted, REASON_ADDRESS_UNREADABLE, STATUS_OK, STATUS_SERVER_ERROR_FLOOR,
    STATUS_TOO_MANY_REQUESTS,
};
use crate::poster::Verdict;

/// Where the answer goes, read from the job's recorded address.
///
/// Accepts the channel ID of a fleet output or the stored address of a thread.
/// An unreadable destination fails before the grant is opened.
pub(super) fn destination(job: &Outgoing) -> Result<Destination, Verdict> {
    Destination::parse(&job.destination)
        .ok_or_else(|| failed(job, REASON_ADDRESS_UNREADABLE, Verdict::Permanent))
}

/// The verdict a status and a body earn, or the event a failure is logged as.
///
/// `Ok` for the one success. `Err` carries the event name, which the caller
/// pairs with [`verdict_of`]. Split because the two are different facts: the
/// verdict decides what happens next, and the event is what an operator greps
/// — and LOG-RENAME keeps event spellings fixed so dashboards keep matching, which a
/// verdict enum has no room to carry.
pub(super) fn classify(status: u16, payload: &str) -> Result<Verdict, (&'static str, Verdict)> {
    if status == STATUS_TOO_MANY_REQUESTS || status >= STATUS_SERVER_ERROR_FLOOR {
        return Err(("slack_post_retryable", Verdict::Retryable));
    }
    if status != STATUS_OK {
        return Err(("slack_post_unexpected_status", Verdict::Permanent));
    }
    // Slack answers 200 with `{"ok": false}` for app-level refusals — a channel
    // that is gone, a scope that was never granted, or transient rate/internal errors.
    match serde_json::from_str::<Accepted>(payload) {
        Ok(body) if body.ok => Ok(Verdict::Delivered),
        Ok(body) if is_transient_slack_error(body.error.as_deref()) => {
            Err(("slack_post_retryable", Verdict::Retryable))
        }
        Ok(_) | Err(_) => Err(("slack_post_app_error", Verdict::Permanent)),
    }
}

fn is_transient_slack_error(code: Option<&str>) -> bool {
    matches!(
        code,
        Some(
            "ratelimited"
                | "service_unavailable"
                | "internal_error"
                | "fatal_error"
                | "request_timeout"
        )
    )
}

/// Logs why a delivery did not land and returns the verdict it earns.
///
/// The event goes to the operator and never to Slack. One site, so a failure
/// added later cannot be the one that forgets to say anything.
pub(super) fn failed(job: &Outgoing, event: &'static str, verdict: Verdict) -> Verdict {
    // Hoisted: see the `tracing` note in the workspace Cargo.toml.
    let error_code = af_core::error_code::APP_VENDOR_DEADLINE.as_str();
    let workspace_id = job.workspace_id.as_str();
    let fleet_id = job.fleet_id.as_str();
    let reason = match verdict {
        Verdict::Delivered | Verdict::Permanent => "permanent",
        Verdict::Retryable | Verdict::RetryAfter(_) => "retryable",
    };
    tracing::warn!(error_code, workspace_id, fleet_id, reason, event);
    verdict
}
