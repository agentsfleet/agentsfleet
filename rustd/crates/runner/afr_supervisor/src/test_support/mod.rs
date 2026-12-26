//! Fakes for the supervisor's seams: the daemon, the engine, its sandbox and
//! guest agent, and the agent. Every one is driven by the suites that use it.
#![expect(
    clippy::unwrap_used,
    clippy::assertions_on_result_states,
    clippy::panic,
    reason = "test support: a fixture that cannot be built is a broken test"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_providers::{Connect as _, Connector};
use af_wire::activity::{ActivityFrame, FleetResponseChunk};
use af_wire::memory::MemoryDelta;
use af_wire::policy::ExecutionPolicy;
use af_wire::tool_detail::{ItemKind, ItemStatus, ToolCallRecord};
use af_wire::tool_trace::{ToolCallStatus, ToolTrace, ToolTraceCall};
use afr_agent::{AgentEngine, AgentRun, Needs, RunOutput};
use afr_agent::{Completed, ExecutionResult, ResultOutcome};
use afr_guest_client::{GuestAgent, ProcessId, Spawn, Unavailable};
use afr_tools::Catalog;
use afr_tools::catalog::{FILE_READ, GIT, HTTP_REQUEST, UPDATE_PLAN};
use afr_tools::stub::Stub;
use bytes::Bytes;
use guffbolt::Usage;
use serde::Serialize;
use tokio::sync::mpsc;
use tokio::time::Instant;
mod daemon;
mod fixtures;
mod git_fixture;
mod landing;
mod resolver;
mod rig;
mod sandbox;

pub(crate) use self::daemon::{
    Calls, activities, bounded, drain, plane, plane_every, plane_with_http,
};
pub(crate) use self::fixtures::{healthy, payload, report_body};
pub(crate) use self::git_fixture::{FIRST_README, FIXTURE_BRANCH, commit, git, head, repository};
pub(crate) use self::landing::{Lander, recorded};
pub(crate) use self::resolver::{Stalled, assigned};
pub(crate) use self::rig::{Rig, daemon, position, reported};
pub(crate) use self::sandbox::{
    AGENT_GONE, Builds, CAPABILITIES, DESTROY, FakeEngine, KILL, Kill, NO_PARK, NO_REFILL,
    NO_SWEEP, Parking, STILL_RUNNING, Sweeps, artifact_reader,
};
pub(crate) use af_egress::testing::FakeResolver;

pub(crate) use crate::test_util::{FENCING, FLEET_ID, RUN_ID, RUNNER_HOST, RUNNER_ID};
/// When every fake run is granted until: thirty seconds after the fixed
/// clock's zero.
pub(crate) const GRANTED_UNTIL: jiff::Timestamp = jiff::Timestamp::constant(30, 0);

/// The cadence and retry delay the fake daemon answers with, in milliseconds.
pub(crate) const INTERVAL_MS: u32 = 1000;

/// The heartbeat interval a fake daemon's welcome announces unless a test names one: a
/// daemon's default. The runner itself only ever reads the interval its daemon sends.
pub(crate) const ROUND: Duration = Duration::from_secs(10);

/// The run lifetime a fake daemon grants: a daemon's default. The runner itself only
/// ever reads the expiry its daemon sends.
pub(crate) const GRANT: Duration = Duration::from_secs(38);

/// The report fields, and the spellings, the run tests read back.
pub(crate) const FAILURE_REASON: &str = "failure_reason";
pub(crate) const OUTCOME: &str = "outcome";
pub(crate) const PROCESSED: &str = "processed";
pub(crate) const RENEWAL_TERMINATE: &str = "renewal_terminate";
pub(crate) const STARTUP_POSTURE: &str = "startup_posture";
pub(crate) const RUNNER_CRASH: &str = "runner_crash";

/// The wall clock every run test reads: fixed at zero, so a run's deadline
/// is measured in the paused tokio time the tests advance.
pub(crate) fn clock() -> Arc<dyn af_core::clock::Clock> {
    Arc::new(af_core::clock::FixedClock::at(jiff::Timestamp::UNIX_EPOCH))
}

/// What the fake daemon does with one call.
pub(crate) enum Answer {
    /// Replies 2xx with these bytes.
    Reply(Bytes),
    /// Replies 201 with these bytes: the verb created what it answers for.
    Created(Bytes),
    /// Fails with this error.
    Fail(crate::Error),
    /// Never answers.
    Stall,
    /// Replies 2xx with these bytes once this long has passed.
    Late(Duration, Bytes),
}

/// A reply of `value`, encoded.
pub(crate) fn json<T: Serialize>(value: &T) -> Answer {
    Answer::Reply(Bytes::from(serde_json::to_vec(value).unwrap()))
}

/// The fixed detail a refusal names, or `None` for a success or a refusal
/// that carries no detail of its own.
pub(crate) fn detail<T>(result: &crate::Result<T>) -> Option<&'static str> {
    use crate::error::ErrorKind;
    match result.as_ref().err()?.kind() {
        ErrorKind::Config { detail }
        | ErrorKind::Boundary { detail, .. }
        | ErrorKind::CaptureLimit { detail }
        | ErrorKind::CaptureUnavailable { detail } => Some(*detail),
        _ => None,
    }
}

/// What the fake agent does with a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Behaviour {
    /// Emits one chunk, drives the guest agent, and answers with one memory delta.
    Answer,
    /// Answers as [`Behaviour::Answer`] does, with three calls' records and
    /// their trace.
    Calls,
    /// Writes a linked CSV and leaves an unrelated link in the answer.
    Delivery,
    /// Fails as an engine, before any sandbox-side call.
    Break,
    /// Never finishes on its own.
    Hang,
    /// Spends tokens, then hands back [`Behaviour::Answer`]'s output once
    /// told to stop, as the real loop does.
    Stops,
    /// Spends tokens, then never finishes, so only the meter can bill the run.
    Spends,
    /// Panics mid-run.
    Panic,
    /// Answers as [`Behaviour::Answer`] does without a sandbox-side call: a
    /// turn that never needs its sandbox.
    Talks,
}

/// An agent engine that counts its runs and how many overlap, admitting
/// through a catalog of stubs: `file_read` and `git` run in the sandbox,
/// `update_plan` and `http_request` in the supervisor, and nothing else is
/// hosted.
#[derive(Debug)]
pub(crate) struct FakeAgent {
    pub(crate) behaviour: Behaviour,
    pub(crate) runs: Arc<AtomicUsize>,
    pub(crate) peak: Arc<AtomicUsize>,
    /// Where each run reports when it began: its first model request, for a
    /// suite to set beside when its sandbox was ready.
    pub(crate) began: Option<mpsc::UnboundedSender<Instant>>,
    /// Where each run reports what its sandbox source lent it: none for an
    /// guest agent, or why there was none. [`Rig`] reads it back.
    pub(crate) lent: Option<mpsc::UnboundedSender<Option<Unavailable>>>,
    running: AtomicUsize,
    catalog: Catalog,
    connect: Connector,
}

impl FakeAgent {
    pub(crate) fn new(behaviour: Behaviour) -> Self {
        Self {
            behaviour,
            runs: Arc::default(),
            peak: Arc::default(),
            began: None,
            lent: None,
            running: AtomicUsize::new(0),
            catalog: Catalog::new(vec![
                Stub::boxed(&FILE_READ),
                Stub::boxed(&GIT),
                Stub::boxed(&UPDATE_PLAN),
                Stub::boxed(&HTTP_REQUEST),
            ]),
            connect: Connector::new().unwrap(),
        }
    }
}

#[async_trait::async_trait]
impl AgentEngine for FakeAgent {
    async fn prepare_durable_task(
        &self,
        _run: &af_wire::run::RunPayload<'_>,
        _verbs: &dyn afr_tools::RunVerbs,
    ) -> afr_agent::Result<Option<afr_agent::PreparedDurableTask>> {
        Ok(None)
    }

    fn admit(&self, policy: &ExecutionPolicy<'_>) -> afr_agent::Result<Needs> {
        self.connect.admit(policy)?;
        let sandbox = self.catalog.select(&policy.tools)?.needs_sandbox();
        Ok(Needs { sandbox })
    }

    async fn run(&self, run: AgentRun<'_>) -> afr_agent::Result<RunOutput> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        let overlapping = self.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.peak.fetch_max(overlapping, Ordering::SeqCst);
        if let Some(began) = &self.began {
            let _reader_gone = began.send(Instant::now());
        }
        run.events
            .emit(ActivityFrame::FleetResponseChunk(FleetResponseChunk {
                text: "hi".into(),
                text_kind: af_wire::activity::StreamTextKind::Answer,
                first_chunk_after_ms: None,
                stream_start: true,
                stream_contiguous: false,
                stream_seq: 0,
            }));
        if !matches!(self.behaviour, Behaviour::Talks | Behaviour::Break) {
            // The turn's first sandbox-side call: it waits for the build.
            let lent = run.agent.get().await;
            if let Some(reader) = &self.lent {
                let _reader_gone = reader.send(lent.err());
            }
            if let Ok(agent) = lent {
                exercise(agent).await;
            }
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
        self.running.fetch_sub(1, Ordering::SeqCst);
        match self.behaviour {
            Behaviour::Answer | Behaviour::Talks => Ok(answer()),
            Behaviour::Calls => Ok(with_calls(3)),
            Behaviour::Delivery => Ok(delivery()),
            Behaviour::Break => {
                Err(af_guest_wire::Error::from(std::io::Error::other("engine broke")).into())
            }
            Behaviour::Hang => std::future::pending().await,
            Behaviour::Stops => {
                run.meter.add(SPENT);
                run.stop.cancelled().await;
                Ok(answer())
            }
            Behaviour::Spends => {
                run.meter.add(SPENT);
                std::future::pending().await
            }
            Behaviour::Panic => panic!("the fake engine panics on purpose"),
        }
    }
}

/// Calls every guest agent method, as a turn's tools would.
async fn exercise(agent: &dyn GuestAgent) {
    let id = ProcessId::new(1);
    assert!(agent.spawn(&Spawn::program("true")).await.is_err());
    assert!(agent.write(id, Bytes::new()).await.is_ok());
    assert!(agent.kill(id).await.is_ok());
    assert!(agent.read_file("a", 1).await.is_ok());
    assert!(agent.write_file("a", Bytes::new()).await.is_ok());
    assert!(agent.list_dir("/").await.is_ok());
}

/// What [`Behaviour::Stops`] and [`Behaviour::Spends`] spend before the run
/// ends them: [`answer`]'s counts.
pub(crate) const SPENT: Usage = Usage {
    input: 3,
    cached_input: 1,
    cache_write: 0,
    cache_write_5m: 0,
    cache_write_1h: 0,
    output: 4,
};

/// The result a successful fake run answers with.
pub(crate) fn answer() -> RunOutput {
    RunOutput {
        folded_through_sequence: None,
        recovery: None,
        task: None,
        result: ExecutionResult {
            outcome: ResultOutcome::Completed(Completed),
            content: "done".into(),
            token_count: 8,
            wall_seconds: 1,
            input_tokens: 3,
            cached_input_tokens: 1,
            output_tokens: 4,
        },
        memory: vec![MemoryDelta {
            key: "k".into(),
            content: "v".into(),
            category: "core".into(),
            visibility: af_wire::memory::Visibility::Fleet,
        }],
        trace: None,
        records: Vec::new(),
    }
}

/// What every call in [`with_calls`] returned.
const CALL_OUTPUT: &str = "ok";

/// The turn every call in [`with_calls`] names.
const CALL_TURN: &str = "019f0000-0000-7000-8000-000000000001";

/// [`answer`], having made `calls` calls: their records and their trace.
pub(crate) fn with_calls(calls: u64) -> RunOutput {
    let mut output = answer();
    output.records = (1..=calls)
        .map(|number| ToolCallRecord {
            call_number: number,
            arguments: serde_json::Map::new(),
            truncated_arguments: false,
            output: CALL_OUTPUT.into(),
            output_line_count: 1,
            truncated: false,
            turn_id: CALL_TURN.into(),
            kind: ItemKind::ToolCall,
            tool: "update_plan".into(),
            status: ItemStatus::Succeeded,
            sources: Vec::new(),
            changes: Vec::new(),
        })
        .collect();
    output.trace = Some(ToolTrace {
        sources_in_items: false,
        calls: (1..=calls)
            .map(|number| ToolTraceCall {
                call_id: number.to_string().into(),
                name: "update_plan".into(),
                arguments: serde_json::Map::new(),
                status: ToolCallStatus::Succeeded,
                recovered: false,
                output_head: Some(CALL_OUTPUT.into()),
                output_tail: None,
                output_line_count: Some(1),
                exit_code: None,
                duration_ms: 1,
                sources: Vec::new(),
                changes: Vec::new(),
            })
            .collect(),
    });
    output
}

/// Only the first twelve links have matching, complete, safe writes.
/// The screenshot is linked even when no browser capture was produced, and the
/// last link's path is longer than a file's may be.
fn delivery() -> RunOutput {
    let mut output = with_calls(18);
    let mut links = Vec::new();
    for call in &mut output.records {
        call.turn_id = payload(RUN_ID, FLEET_ID).event.turn_id;
        if call.call_number == 18 {
            call.tool = "screenshot".into();
            links.push("[image](/workspace/screenshot.png)".to_owned());
            continue;
        }
        call.tool = "file_write".into();
        call.truncated_arguments = call.call_number == 17;
        let path = format!("report-{}.csv", call.call_number);
        links.push(format!("[report](/workspace/{path})"));
        call.arguments.insert("path".into(), path.into());
        let content = if call.call_number == 13 {
            "PRIVATE KEY-----"
        } else {
            "hello"
        };
        call.arguments.insert("content".into(), content.into());
    }
    output.result.content = format!(
        "{} [other](/workspace/unrelated.txt) [repeat](/workspace/report-1.csv) \
         [far](/workspace/{}far.csv)",
        links.join(" "),
        "deep/".repeat(600)
    )
    .into();
    output
}
