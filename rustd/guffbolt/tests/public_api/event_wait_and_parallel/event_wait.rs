//! Reactive zero-token `EventWait` loop tests backed by real background processes.

use std::time::Duration;

use guffbolt::tools::env::LocalEnv;
use guffbolt::tools::process::Sessions;
use guffbolt::tools::{Context, ContextTool, ToolsConfig};
use guffbolt::{
    Call, CallRef, Conversation, DriveState, Ending, EventWaitSource as _, Input, Message, Plain,
    Request, RuntimeEvent, SessionsEventSource, ToolFuture, ToolSpec, Tools, Transcript,
    Unobserved, Window, drive,
};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::script::{Failure, Play, Script, call};

use super::transcript_with;

struct ProcessConv<'a> {
    model: &'a Script,
    tools: Tools<ContextTool<'a>>,
    sessions: &'a Sessions,
    transcript: Transcript,
    stop: CancellationToken,
}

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
        Request {
            model: "script",
            instructions: "test",
            messages: &window.messages,
            tools,
            cache_key: "wait",
            max_output_tokens: None,
            single_attempt: false,
        }
    }
    fn dispatch<'a>(&'a self, call: &'a Call, call_ref: &'a CallRef) -> ToolFuture<'a> {
        let context = Context {
            run_id: "eval-run",
            call_ref,
            wake: None,
        };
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

#[tokio::test]
async fn test_drive_waits_reactively_at_zero_tokens_for_background_process() {
    let dir = tempfile::tempdir().expect("tempdir");
    let env = LocalEnv::new(dir.path()).expect("local env");
    let sessions = Sessions::default();
    let config = ToolsConfig::new(["run_command", "manage_process"]).expect("config");
    let built = Tools::builder()
        .with_env(&env)
        .with_sessions(&sessions)
        .build(&config)
        .expect("tools");
    let model = Script::default().plays(
        "wait",
        [
            call(
                "run_command",
                json!({"command_line": "sleep 0.25; printf built-ok", "wait_ms_before_async": 40}),
            ),
            Play::Say("Build started, waiting reactively."),
            Play::Say("Build succeeded with built-ok."),
        ],
    );
    let mut conv = ProcessConv {
        model: &model,
        tools: built,
        sessions: &sessions,
        transcript: transcript_with("run build"),
        stop: CancellationToken::new(),
    };
    let mut state = DriveState::default();
    let ending = tokio::time::timeout(
        Duration::from_secs(5),
        drive(&mut conv, &mut Plain, &mut state),
    )
    .await
    .expect("reactive EventWait wakes on Exited");
    assert!(matches!(ending, Ending::Answered(ref s) if s == "Build succeeded with built-ok."));
    assert_eq!(
        model.sent_by("wait").len(),
        3,
        "zero polling turns while waiting"
    );
    let saw_exited = conv.transcript.messages().iter().any(|msg| match msg {
        Message::User(text) => text.contains("[ProcessEvent: Exited]") && text.contains("built-ok"),
        _ => false,
    });
    assert!(saw_exited, "ProcessEvent::Exited delivered to transcript");

    assert_event_wait_cancels_cleanly(&env, &config).await;
}

async fn assert_event_wait_cancels_cleanly(env: &LocalEnv, config: &ToolsConfig) {
    let cancel_sessions = Sessions::default();
    let cancel_tools = Tools::builder()
        .with_env(env)
        .with_sessions(&cancel_sessions)
        .build(config)
        .expect("tools");
    let cancel_model = Script::default().plays(
        "wait",
        [
            call(
                "run_command",
                json!({"command_line": "sleep 30", "wait_ms_before_async": 40}),
            ),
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
    let mut cancel_conv = ProcessConv {
        model: &cancel_model,
        tools: cancel_tools,
        sessions: &cancel_sessions,
        transcript: transcript_with("run long job"),
        stop,
    };
    let mut cancel_state = DriveState::default();
    let cancel_ending = tokio::time::timeout(
        Duration::from_secs(3),
        drive(&mut cancel_conv, &mut Plain, &mut cancel_state),
    )
    .await
    .expect("cancel interrupts EventWait");
    stopper.await.expect("stopper joins");
    assert!(matches!(cancel_ending, Ending::Stopped));
    assert_eq!(cancel_model.sent_by("wait").len(), 2);
    assert_eq!(cancel_sessions.close_all(env).await, 1);
}
