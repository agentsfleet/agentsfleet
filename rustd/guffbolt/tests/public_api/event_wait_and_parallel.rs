//! Reactive `EventWait` and bounded parallel read-only tool execution tests.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use guffbolt::tools::env::LocalEnv;
use guffbolt::tools::process::Sessions;
use guffbolt::tools::{Context, ContextTool, ToolsConfig};
use guffbolt::{
    Call, CallRef, Conversation, DriveState, Ending, EventWaitSource as _, Input, Message, Plain,
    Request, RuntimeEvent, SessionsEventSource, ToolFuture, ToolOutput, ToolSpec, Tools,
    Transcript, Unobserved, Window, drive, is_read_only_parallel,
};
use serde_json::json;
use tokio::sync::Barrier;
use tokio_util::sync::CancellationToken;

use crate::script::{Failure, Play, Script, call};

const READ_A: &str = "file_read";
const READ_B: &str = "manage_process";
const WRITE_A: &str = "file_write";

fn transcript_with(prompt: &str) -> Transcript {
    let mut t = Transcript::default();
    t.push(Message::User(prompt.to_owned()));
    t
}

struct ParallelConv<'a> {
    model: &'a Script,
    transcript: Transcript,
    stop: CancellationToken,
    read_barrier: Option<Arc<Barrier>>,
    write_active: Arc<AtomicUsize>,
    write_peak: Arc<AtomicUsize>,
    write_order: Arc<Mutex<Vec<String>>>,
    cancel_on_reads: Option<Arc<Barrier>>,
}

impl Conversation for ParallelConv<'_> {
    type Failure = Failure;
    type Model = Script;
    type Observer = Unobserved;

    fn transcript(&mut self) -> &mut Transcript {
        &mut self.transcript
    }
    fn take_input(&mut self) -> impl Future<Output = Vec<Input>> {
        std::future::ready(Vec::new())
    }
    fn model(&self) -> &Script {
        self.model
    }
    fn observer(&self) -> &Unobserved {
        &Unobserved
    }
    fn offered(&self) -> Vec<ToolSpec<'_>> {
        Vec::new()
    }
    fn request<'a>(&'a self, window: &'a Window, tools: &'a [ToolSpec<'a>]) -> Request<'a> {
        Request { model: "script", instructions: "test", messages: &window.messages, tools, cache_key: "parallel", max_output_tokens: None, single_attempt: false }
    }
    fn dispatch<'a>(&'a self, call: &'a Call, _call_ref: &'a CallRef) -> ToolFuture<'a> {
        let name = call.name.clone();
        let tag = call
            .arguments
            .get("tag")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("x")
            .to_owned();
        let delay_ms = call
            .arguments
            .get("delay_ms")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(0);
        let (read_barrier, cancel_barrier) =
            (self.read_barrier.clone(), self.cancel_on_reads.clone());
        let (write_active, write_peak, write_order) = (
            Arc::clone(&self.write_active),
            Arc::clone(&self.write_peak),
            Arc::clone(&self.write_order),
        );
        let read_only = is_read_only_parallel(call);
        Box::pin(async move {
            if read_only {
                if let Some(barrier) = cancel_barrier {
                    barrier.wait().await;
                    std::future::pending::<()>().await;
                }
                if let Some(barrier) = read_barrier {
                    barrier.wait().await;
                }
                if delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                }
                return ToolOutput::succeeded(format!("read:{name}:{tag}"));
            }
            let now = write_active.fetch_add(1, Ordering::SeqCst) + 1;
            write_peak.fetch_max(now, Ordering::SeqCst);
            write_order
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(format!("{name}:{tag}"));
            tokio::time::sleep(Duration::from_millis(15)).await;
            write_active.fetch_sub(1, Ordering::SeqCst);
            ToolOutput::succeeded(format!("write:{name}:{tag}"))
        })
    }
    fn stop(&self) -> &CancellationToken {
        &self.stop
    }
    fn silent(&self, cut: bool) -> Failure {
        Failure::Silent(cut)
    }
}

#[tokio::test]
async fn test_drive_runs_read_only_tools_parallel_ordered_and_cancels_cleanly() {
    for (name, args, expected) in [
        ("file_read", json!({"path": "a.rs"}), true),
        ("manage_process", json!({"action": "status", "process_id": 1}), true),
        ("manage_process", json!({"action": "list"}), true),
        ("manage_process", json!({"action": "send_input", "process_id": 1, "input": "x"}), false),
        ("manage_process", json!({"action": "kill", "process_id": 1}), false),
    ] {
        let c = Call { id: "1".into(), name: name.into(), arguments: args };
        assert_eq!(is_read_only_parallel(&c), expected, "{name}");
    }

    let model = Script::default().plays(
        "parallel",
        [
            Play::Call(vec![
                (READ_A, json!({"tag": "first", "delay_ms": 30})),
                (READ_B, json!({"action": "status", "process_id": 1, "tag": "second", "delay_ms": 15})),
                (READ_A, json!({"tag": "third", "delay_ms": 0})),
                (WRITE_A, json!({"tag": "edit1"})),
                (READ_B, json!({"action": "send_input", "process_id": 1, "input": "y", "tag": "edit2"})),
            ]),
            Play::Say("all done"),
        ],
    );
    let mut conv = ParallelConv {
        model: &model,
        transcript: transcript_with("inspect and edit"),
        stop: CancellationToken::new(),
        read_barrier: Some(Arc::new(Barrier::new(3))),
        write_active: Arc::new(AtomicUsize::new(0)),
        write_peak: Arc::new(AtomicUsize::new(0)),
        write_order: Arc::new(Mutex::new(Vec::new())),
        cancel_on_reads: None,
    };
    let mut state = DriveState::default();
    let ending = tokio::time::timeout(Duration::from_secs(3), drive(&mut conv, &mut Plain, &mut state))
        .await
        .expect("3 parallel reads clear barrier without deadlock");
    assert!(matches!(ending, Ending::Answered(ref s) if s == "all done"));
    assert_eq!(conv.write_peak.load(Ordering::SeqCst), 1);
    let outputs: Vec<&str> = conv
        .transcript
        .messages()
        .iter()
        .filter_map(|msg| match msg {
            Message::ToolResult { output, .. } => Some(output.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        outputs,
        vec![
            "read:file_read:first",
            "read:manage_process:second",
            "read:file_read:third",
            "write:file_write:edit1",
            "write:manage_process:edit2",
        ]
    );

    let cancel_model = Script::default().plays(
        "parallel",
        [Play::Call(vec![
            (READ_A, json!({"tag": "c1"})),
            (READ_A, json!({"tag": "c2"})),
            (READ_A, json!({"tag": "c3"})),
        ])],
    );
    let stop = CancellationToken::new();
    let barrier = Arc::new(Barrier::new(4));
    let mut cancel_conv = ParallelConv {
        model: &cancel_model,
        transcript: transcript_with("cancel mid-reads"),
        stop: stop.clone(),
        read_barrier: None,
        write_active: Arc::new(AtomicUsize::new(0)),
        write_peak: Arc::new(AtomicUsize::new(0)),
        write_order: Arc::new(Mutex::new(Vec::new())),
        cancel_on_reads: Some(Arc::clone(&barrier)),
    };
    let trigger = tokio::spawn({
        let stop = stop.clone();
        async move {
            barrier.wait().await;
            stop.cancel();
        }
    });
    let mut cancel_state = DriveState::default();
    let cancel_ending = tokio::time::timeout(
        Duration::from_secs(3),
        drive(&mut cancel_conv, &mut Plain, &mut cancel_state),
    )
    .await
    .expect("cancellation aborts in-flight parallel reads immediately");
    trigger.await.expect("cancel trigger joins");
    assert!(matches!(cancel_ending, Ending::Stopped));
}

#[cfg(unix)]
struct ProcessConv<'a> {
    model: &'a Script,
    tools: Tools<ContextTool<'a>>,
    sessions: &'a Sessions,
    transcript: Transcript,
    stop: CancellationToken,
}

#[cfg(unix)]
impl Conversation for ProcessConv<'_> {
    type Failure = Failure;
    type Model = Script;
    type Observer = Unobserved;

    fn transcript(&mut self) -> &mut Transcript {
        &mut self.transcript
    }
    fn take_input(&mut self) -> impl Future<Output = Vec<Input>> {
        std::future::ready(Vec::new())
    }
    fn model(&self) -> &Script {
        self.model
    }
    fn observer(&self) -> &Unobserved {
        &Unobserved
    }
    fn offered(&self) -> Vec<ToolSpec<'_>> {
        self.tools.specs().collect()
    }
    fn request<'a>(&'a self, window: &'a Window, tools: &'a [ToolSpec<'a>]) -> Request<'a> {
        Request { model: "script", instructions: "test", messages: &window.messages, tools, cache_key: "wait", max_output_tokens: None, single_attempt: false }
    }
    fn dispatch<'a>(&'a self, call: &'a Call, call_ref: &'a CallRef) -> ToolFuture<'a> {
        let context = Context { run_id: "eval-run", call_ref, wake: None };
        self.tools.dispatch(&call.name, &call.arguments, context)
    }
    fn stop(&self) -> &CancellationToken {
        &self.stop
    }
    fn silent(&self, cut: bool) -> Failure {
        Failure::Silent(cut)
    }
    fn has_active_background_work(&self) -> bool {
        SessionsEventSource::new(self.sessions).has_active_work()
    }
    async fn next_runtime_event(&mut self) -> Option<RuntimeEvent> {
        SessionsEventSource::new(self.sessions).next_event().await
    }
}

#[cfg(unix)]
#[tokio::test]
async fn test_drive_waits_reactively_at_zero_tokens_for_background_process() {
    let dir = tempfile::tempdir().expect("tempdir");
    let env = LocalEnv::new(dir.path()).expect("local env");
    let sessions = Sessions::default();
    let config = ToolsConfig::new(["run_command", "manage_process"]).expect("config");
    let built = Tools::builder().with_env(&env).with_sessions(&sessions).build(&config).expect("tools");
    let model = Script::default().plays(
        "wait",
        [
            call("run_command", json!({"command_line": "sleep 0.25; printf built-ok", "wait_ms_before_async": 40})),
            Play::Say("Build started, waiting reactively."),
            Play::Say("Build succeeded with built-ok."),
        ],
    );
    let mut conv = ProcessConv { model: &model, tools: built, sessions: &sessions, transcript: transcript_with("run build"), stop: CancellationToken::new() };
    let mut state = DriveState::default();
    let ending = tokio::time::timeout(Duration::from_secs(5), drive(&mut conv, &mut Plain, &mut state))
        .await
        .expect("reactive EventWait wakes on Exited");
    assert!(matches!(ending, Ending::Answered(ref s) if s == "Build succeeded with built-ok."));
    assert_eq!(model.sent_by("wait").len(), 3, "zero polling turns while waiting");
    let saw_exited = conv.transcript.messages().iter().any(|msg| match msg {
        Message::User(text) => text.contains("[ProcessEvent: Exited]") && text.contains("built-ok"),
        _ => false,
    });
    assert!(saw_exited, "ProcessEvent::Exited delivered to transcript");

    let cancel_sessions = Sessions::default();
    let cancel_tools = Tools::builder().with_env(&env).with_sessions(&cancel_sessions).build(&config).expect("tools");
    let cancel_model = Script::default().plays(
        "wait",
        [
            call("run_command", json!({"command_line": "sleep 30", "wait_ms_before_async": 40})),
            Play::Say("Waiting for long job."),
        ],
    );
    let stop = CancellationToken::new();
    let stopper = tokio::spawn({
        let stop = stop.clone();
        async move {
            tokio::time::sleep(Duration::from_millis(120)).await;
            stop.cancel();
        }
    });
    let mut cancel_conv = ProcessConv { model: &cancel_model, tools: cancel_tools, sessions: &cancel_sessions, transcript: transcript_with("run long job"), stop };
    let mut cancel_state = DriveState::default();
    let cancel_ending = tokio::time::timeout(Duration::from_secs(3), drive(&mut cancel_conv, &mut Plain, &mut cancel_state))
        .await
        .expect("cancel interrupts EventWait");
    stopper.await.expect("stopper joins");
    assert!(matches!(cancel_ending, Ending::Stopped));
    assert_eq!(cancel_model.sent_by("wait").len(), 2);
    assert_eq!(cancel_sessions.close_all(&env).await, 1);
}
