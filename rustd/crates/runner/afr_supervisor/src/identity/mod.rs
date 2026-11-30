//! Which runner this is, as the daemon names it, and the span every run's
//! work runs under.
//!
//! The daemon's own row is read once from `GET /v1/runners/me` and kept, so
//! each span names the runner that opened it and a farm of runners is told
//! apart in the traces, each joining its daemon record. A daemon that cannot
//! say yet costs the span its runner fields and nothing else: no run waits
//! on telemetry, and the next run asks again.

use af_observability::semconv::{
    ATTR_AGENT_ID, ATTR_RUN_ID, ATTR_RUNNER_CHECKOUT_MS, ATTR_RUNNER_CHECKPOINT_MS,
    ATTR_RUNNER_EGRESS_MS, ATTR_RUNNER_FIRST_TOKEN_MS, ATTR_RUNNER_HOST, ATTR_RUNNER_ID,
    ATTR_RUNNER_MEMORY_MS, ATTR_RUNNER_MODEL_MS, ATTR_RUNNER_PREPARE_MS, ATTR_RUNNER_REPORT_MS,
    ATTR_RUNNER_SANDBOX_MS, ATTR_RUNNER_SANDBOX_WAIT_MS, ATTR_RUNNER_TOOLS_MS, ATTR_SANDBOX_REUSED,
    ATTR_TURN_ID, RUNNER_SCOPE_NAME, SPAN_RUNNER_RUN,
};
use af_wire::run::RunPayload;
use af_wire::runner::SelfResponse;
use tokio::sync::OnceCell;
use tracing::Span;
use tracing::field::Empty;

use crate::client::ControlPlane;
use crate::error::Result;

/// The log line a failed read of this runner's row writes.
const EVENT_IDENTITY_FAILED: &str = "runner_identity_failed";

/// This runner, as the daemon names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Identity {
    /// The daemon's id for the runner's row.
    pub(crate) runner_id: Box<str>,
    /// The host the runner reported itself on.
    pub(crate) host: Box<str>,
}

/// This runner's identity, read once and then shared without a lock.
#[derive(Debug, Default)]
pub(crate) struct Whoami(OnceCell<Identity>);

impl Whoami {
    /// This runner's identity; `None` while the daemon cannot say, which the
    /// log records.
    pub(crate) async fn get(&self, plane: &ControlPlane) -> Option<&Identity> {
        match self.0.get_or_try_init(|| read(plane)).await {
            Ok(identity) => Some(identity),
            Err(failure) => {
                let code = failure.code().as_str();
                let event = EVENT_IDENTITY_FAILED;
                tracing::warn!(error_code = code, event);
                None
            }
        }
    }
}

/// Reads this runner's row.
async fn read(plane: &ControlPlane) -> Result<Identity> {
    let body = plane.me().await?;
    let me: SelfResponse<'_> = body.decode()?;
    Ok(Identity {
        runner_id: me.id.into(),
        host: me.host_id.into(),
    })
}

/// The span `run`'s work runs under, naming `identity`'s runner when known.
///
/// The root of the run's own trace: no trace context crosses the runner
/// protocol, so the event identifier is what joins it to the daemon's
/// `fleet.delivery` span for the same event. That span carries no run
/// identifier, so a redelivered event joins every run that ran it; the
/// run identifier on this span tells those runs apart. The segment fields
/// stay empty until the run concludes, and a segment it never reached stays
/// off the span.
pub(crate) fn run_span(identity: Option<&Identity>, run: &RunPayload<'_>) -> Span {
    let runner_id = identity.map(|known| &*known.runner_id);
    let host = identity.map(|known| &*known.host);
    let run_id = run.run_id.as_ref();
    let turn_id = run.event.turn_id.as_ref();
    let fleet_id = run.event.fleet_id.as_ref();
    tracing::info_span!(
        target: RUNNER_SCOPE_NAME,
        SPAN_RUNNER_RUN,
        { ATTR_RUNNER_ID } = runner_id,
        { ATTR_RUNNER_HOST } = host,
        { ATTR_RUN_ID } = run_id,
        { ATTR_TURN_ID } = turn_id,
        { ATTR_AGENT_ID } = fleet_id,
        { ATTR_SANDBOX_REUSED } = Empty,
        { ATTR_RUNNER_MEMORY_MS } = Empty,
        { ATTR_RUNNER_SANDBOX_MS } = Empty,
        { ATTR_RUNNER_EGRESS_MS } = Empty,
        { ATTR_RUNNER_PREPARE_MS } = Empty,
        { ATTR_RUNNER_CHECKOUT_MS } = Empty,
        { ATTR_RUNNER_SANDBOX_WAIT_MS } = Empty,
        { ATTR_RUNNER_MODEL_MS } = Empty,
        { ATTR_RUNNER_TOOLS_MS } = Empty,
        { ATTR_RUNNER_CHECKPOINT_MS } = Empty,
        { ATTR_RUNNER_REPORT_MS } = Empty,
        { ATTR_RUNNER_FIRST_TOKEN_MS } = Empty,
    )
}

#[cfg(test)]
mod tests;
