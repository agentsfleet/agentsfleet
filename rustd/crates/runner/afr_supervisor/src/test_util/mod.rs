//! A healthy daemon, as this crate's own suites fake it.
//!
//! A suite outside the crate fakes the same one from here (`M-TEST-UTIL`):
//! the fixture run, the identifiers it carries, and the reply a healthy
//! daemon gives each route.

#[cfg(feature = "test-util")]
mod native;
#[cfg(feature = "test-util")]
mod session;
#[cfg(feature = "test-util")]
pub use native::NativeDaemon;
#[cfg(feature = "test-util")]
pub use session::Session;

/// How long HTTP/3 is passed over after it fails while HTTP/2 works, for a test that
/// must outlast the window before a reconnect tries HTTP/3 again.
pub const HTTP3_SKIP: std::time::Duration = crate::downlink::reconnect::HTTP3_SKIP;

use std::borrow::Cow;

use af_wire::context::ContextLoadResponse;
use af_wire::fold::FoldResponse;
use af_wire::memory::{MemoryCaptureResponse, MemoryLoadResponse, MemoryRecallResponse};
use af_wire::paths::{
    RUN_ITEMS_SUFFIX, RUN_MEMORY_SUFFIX, RUNNER_MEMORY_RECALL_SUFFIX, RUNNER_RUNS, RUNNER_SELF,
};
use af_wire::protocol::UsageAckResponse;
use af_wire::report::ReportResponse;
use af_wire::runner::{AssignedPolicy, HeartbeatResponse, HeartbeatStatus, SelfResponse};
use af_wire::tool_detail::ToolCallRecordsStored;
use serde::Serialize;
use serde_json::Value;

use crate::client::Verb;

/// The run every suite is granted, with its identifiers left for the suite
/// to fill.
pub const RUN_JSON: &str = include_str!("../test_support/run.json");
/// A canonical run identifier.
pub const RUN_ID: &str = "01890a5d-ac96-774b-bcce-b302099a8057";
/// A canonical fleet identifier.
pub const FLEET_ID: &str = "01890a5d-ac96-774b-bcce-b302099a8058";
/// The fencing token the fixture run carries.
pub const FENCING: u64 = 504;
/// The scope a healthy daemon assigns the fixture fleet's saved context.
pub const CONTEXT_SCOPE: &str = "fleet:01890a5d-ac96-774b-bcce-b302099a8058";
/// The id a healthy daemon names this runner by.
pub const RUNNER_ID: &str = "01890a5d-ac96-774b-bcce-b302099a8059";
/// The host a healthy daemon has this runner on.
pub const RUNNER_HOST: &str = "host-7";
/// The GET method, as a request line spells it.
const GET: &str = "GET";
/// The status a healthy daemon reports this runner in.
const ACTIVE: &str = "active";

/// What sets one healthy daemon apart from another: the posture it assigns,
/// the cadence it asks for, and when a renewal is granted until.
#[derive(Debug, Clone)]
pub struct Healthy {
    /// The assignment every beat carries.
    pub assigned: AssignedPolicy<'static>,
    /// How often to beat and to ask for a run again, in milliseconds.
    pub interval_ms: u32,
    /// When a renewal is granted until.
    pub granted_until: jiff::Timestamp,
}

impl Healthy {
    /// The reply to a `method` request for `path`: a route with no reply of
    /// its own is acknowledged.
    #[must_use]
    pub fn reply(&self, method: &str, path: &str) -> Value {
        self.to(routed(method, path))
    }

    /// The reply to `verb`, or the acknowledgement when it has none of its
    /// own.
    pub(crate) fn to(&self, verb: Option<Verb>) -> Value {
        match verb {
            // Durable-task fixtures supply their native receipts explicitly.
            Some(
                Verb::DurableTaskInputs
                | Verb::DurableTaskBindings
                | Verb::DurableTaskControl
                | Verb::DurableTaskInputReceipt
                | Verb::DurableTaskDecisionReserve
                | Verb::DurableTaskDecisionRecord
                | Verb::DurableTaskEffectPublish
                | Verb::DurableTaskEffects
                | Verb::DurableTaskEffect
                | Verb::DurableTaskCheckpointPlan
                | Verb::DurableTaskCheckpointCommit
                | Verb::DurableTaskCheckpointPageWrite
                | Verb::DurableTaskCheckpointPage
                | Verb::DurableTaskCheckpointObjectsRegister
                | Verb::DurableTaskCheckpointUploads
                | Verb::DurableTaskCheckpointAuthorizations
                | Verb::DurableTaskCheckpointPin
                | Verb::DurableTaskCheckpointPinRelease
                | Verb::TurnCheckpoint
                // Web fixtures supply their own vendor results.
                | Verb::WebSearch
                | Verb::WebExtract
                // A context save names a version only its fixture knows.
                | Verb::ContextSave
                // The native opening is a stream, never an HTTP fixture route.
                | Verb::Artifacts
                | Verb::Open,
            ) => Value::Null,
            // A healthy daemon whose fleet has no saved context yet.
            Some(Verb::ContextLoad) => value(&ContextLoadResponse {
                scope: CONTEXT_SCOPE.to_owned(),
                resource_version: 0,
                checkpoint: None,
            }),
            Some(Verb::Heartbeat) => self.heartbeat(),
            Some(Verb::Renew) => Self::renewed(),
            Some(Verb::Load) => value(&MemoryLoadResponse {
                memory: Vec::new(),
                shared: Vec::new(),
                publish: false,
            }),
            Some(Verb::Capture) => value(&MemoryCaptureResponse {
                stored: 1,
                skipped: 0,
            }),
            Some(Verb::Recall) => value(&MemoryRecallResponse {
                memory: Vec::new(),
                shared: Vec::new(),
            }),
            Some(Verb::Items) => value(&ToolCallRecordsStored {
                stored_count: 1,
                skipped_count: 0,
            }),
            Some(Verb::Me) => self.me(),
            // A healthy daemon with no message waiting for the run.
            Some(Verb::Folds) => value(&FoldResponse::default()),
            Some(
                Verb::Progress
                | Verb::Report
                | Verb::Mint
                | Verb::TimerCreate
                | Verb::TimerList
                | Verb::TimerCancel
                | Verb::Message
                | Verb::Notify
                | Verb::FleetList
                | Verb::FleetTurns
                | Verb::FleetSteer
                | Verb::TriggerAdd
                | Verb::TriggerList
                | Verb::TriggerRemove
                | Verb::Access
                | Verb::SubagentDefine
                | Verb::SubagentInvoke
                | Verb::SubagentMessage
                | Verb::SubagentList
                | Verb::SubagentKill
                | Verb::SubagentKillAll,
            )
            | None => value(&ReportResponse { ok: true, park: None }),
        }
    }

    /// A usage acknowledgement: nothing recorded yet.
    fn renewed() -> Value {
        value(&UsageAckResponse {
            recorded_through: None,
        })
    }

    /// A healthy beat: the assignment this daemon was given.
    fn heartbeat(&self) -> Value {
        value(&HeartbeatResponse {
            status: HeartbeatStatus::Ok,
            assigned_policy: self.assigned.clone(),
            degraded: false,
            degraded_reason: None,
            selftest_requested: false,
            release_parked: Vec::new(),
        })
    }

    /// This runner as a healthy daemon names it, on the assigned tier.
    fn me(&self) -> Value {
        value(&SelfResponse {
            id: RUNNER_ID.into(),
            status: ACTIVE.into(),
            host_id: RUNNER_HOST.into(),
            sandbox_tier: Cow::Owned(
                value(&self.assigned.sandbox_tier)
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            ),
            last_seen_at: jiff::Timestamp::UNIX_EPOCH,
            assigned_policy: self.assigned.clone(),
            achievable: None,
            degraded: false,
            degraded_reason: None,
        })
    }
}

/// The verb a `method` request for `path` is, among those a healthy daemon
/// answers with a reply of its own; none for a route it only acknowledges.
fn routed(method: &str, path: &str) -> Option<Verb> {
    let path = path.split_once('?').map_or(path, |(path, _query)| path);
    let held = path
        .strip_prefix(RUNNER_RUNS)
        .and_then(|rest| rest.strip_prefix('/'))
        .and_then(|rest| rest.split_once('/'))
        .map(|(_run, suffix)| suffix);
    let memory_recall = concatcp_memory_recall();
    match (path, held) {
        (RUNNER_SELF, _) => Some(Verb::Me),
        (_, Some(RUN_ITEMS_SUFFIX)) => Some(Verb::Items),
        (_, Some(af_wire::paths::RUN_ARTIFACTS_SUFFIX)) => Some(Verb::Artifacts),
        (_, Some(suffix)) if suffix == memory_recall => Some(Verb::Recall),
        (_, Some(RUN_MEMORY_SUFFIX)) if method == GET => Some(Verb::Load),
        (_, Some(RUN_MEMORY_SUFFIX)) => Some(Verb::Capture),
        _ => None,
    }
}

fn concatcp_memory_recall() -> String {
    format!("{RUN_MEMORY_SUFFIX}/{RUNNER_MEMORY_RECALL_SUFFIX}")
}

/// `reply` as the JSON a daemon sends.
fn value(reply: &impl Serialize) -> Value {
    serde_json::to_value(reply)
        .unwrap_or_else(|never| unreachable!("a wire reply always encodes: {never}"))
}

/// A loopback listener a fake daemon or collector serves on, aborted when
/// its owner drops it.
#[cfg(feature = "test-util")]
#[derive(Debug)]
pub struct Listener {
    /// Where the fake answers, as `http://127.0.0.1:<port>`.
    pub url: String,
    stop: tokio_util::sync::CancellationToken,
    task: tokio::task::JoinHandle<std::io::Result<()>>,
}

#[cfg(feature = "test-util")]
impl Listener {
    /// Serves `app` on a fresh loopback port.
    ///
    /// # Errors
    /// No loopback port binds, or the bound one has no address.
    pub async fn serve(app: axum::Router) -> std::io::Result<Self> {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        let url = format!("http://{}", listener.local_addr()?);
        let stop = tokio_util::sync::CancellationToken::new();
        let stopped = stop.clone();
        let task = tokio::spawn(async move {
            axum::serve(listener, app)
                .with_graceful_shutdown(stopped.cancelled_owned())
                .await
        });
        Ok(Self { url, stop, task })
    }

    /// Stops serving and waits for the listener to finish.
    ///
    /// # Errors
    /// The listener did not finish within ten seconds, panicked, or failed.
    pub async fn stop(&mut self) -> std::io::Result<()> {
        self.stop.cancel();
        tokio::time::timeout(std::time::Duration::from_secs(10), &mut self.task)
            .await
            .map_err(std::io::Error::other)?
            .map_err(std::io::Error::other)?
    }
}

#[cfg(feature = "test-util")]
impl Drop for Listener {
    fn drop(&mut self) {
        self.stop.cancel();
        self.task.abort();
    }
}

#[cfg(test)]
mod tests;
