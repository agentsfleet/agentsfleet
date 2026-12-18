//! Reactive zero-token `EventWait` with processes, inbox input, and child notices.

use std::collections::VecDeque;
use std::time::Duration;

use guffbolt::tools::env::LocalEnv;
use guffbolt::tools::process::Sessions;
use guffbolt::tools::{Context, ContextTool, ToolsConfig};
use guffbolt::{
    Call, CallRef, Conversation, DriveState, Ending, Input, Message, Part, Plain, Request,
    RuntimeEvent, ToolFuture, ToolSpec, Tools, Transcript, Unobserved, Window, drive,
    format_process_event,
};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::script::{Failure, Play, Script, call};

use super::transcript_with;

struct ProcessConv<'a> {
    model: &'a Script,
    tools: Tools<ContextTool<'a>>,
    runtime: Runtime<'a>,
    transcript: Transcript,
    stop: CancellationToken,
}

enum Runtime<'a> {
    Sessions(&'a Sessions),
    Signals {
        pending: VecDeque<Signal>,
        input: Vec<Input>,
    },
}

enum Signal {
    Inbox(Vec<Input>),
    Child(String),
    End,
}

impl Conversation for ProcessConv<'_> {
    type Failure = Failure;
    type Model = Script;
    type Observer = Unobserved;

    fn transcript(&mut self) -> &mut Transcript {
        &mut self.transcript
    }
    fn take_input(&mut self) -> impl Future<Output = Vec<Input>> {
        std::future::ready(match &mut self.runtime {
            Runtime::Sessions(_) => Vec::new(),
            Runtime::Signals { input, .. } => std::mem::take(input),
        })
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
        match &self.runtime {
            Runtime::Sessions(sessions) => sessions.has_pending_work(),
            Runtime::Signals { pending, .. } => !pending.is_empty(),
        }
    }
    async fn next_runtime_event(&mut self) -> Option<RuntimeEvent> {
        match &mut self.runtime {
            Runtime::Sessions(sessions) => {
                if !sessions.has_pending_work() {
                    return None;
                }
                let event = sessions.next_event().await;
                Some(RuntimeEvent::Process(format_process_event(&event)))
            }
            Runtime::Signals { pending, input } => match pending.pop_front()? {
                Signal::Inbox(new) => {
                    *input = new;
                    Some(RuntimeEvent::InboxReady)
                }
                Signal::Child(text) => Some(RuntimeEvent::Child(text)),
                Signal::End => None,
            },
        }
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
        runtime: Runtime::Sessions(&sessions),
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
        Message::User { parts } => parts
            .iter()
            .filter_map(Part::as_text)
            .any(|text| text.contains("[ProcessEvent: Exited]") && text.contains("built-ok")),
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
        runtime: Runtime::Sessions(&cancel_sessions),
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

#[tokio::test]
async fn event_wait_ignores_an_empty_inbox_then_finishes_when_the_event_source_runs_out() {
    for signals in [vec![Signal::Inbox(Vec::new())], vec![Signal::End]] {
        let model = Script::default().plays("wait", [Play::Say("Already answered.")]);
        let mut conv = ProcessConv {
            model: &model,
            tools: Tools::new(Vec::new()),
            runtime: Runtime::Signals {
                pending: signals.into(),
                input: Vec::new(),
            },
            transcript: transcript_with("answer"),
            stop: CancellationToken::new(),
        };
        let ending = drive(&mut conv, &mut Plain, &mut DriveState::default()).await;

        assert!(matches!(ending, Ending::Answered(ref text) if text == "Already answered."));
        assert_eq!(model.sent_by("wait").len(), 1);
    }
}

#[tokio::test]
async fn event_wait_delivers_child_and_inbox_messages_before_the_following_model_calls() {
    let model = Script::default().plays(
        "wait",
        [
            Play::Say("Waiting."),
            Play::Say("Child reached out."),
            Play::Say("Follow-up complete."),
        ],
    );
    let mut conv = ProcessConv {
        model: &model,
        tools: Tools::new(Vec::new()),
        runtime: Runtime::Signals {
            pending: VecDeque::from([
                Signal::Child("Child task completed".to_owned()),
                Signal::Inbox(vec![Input::from("Include the summary".to_owned())]),
            ]),
            input: Vec::new(),
        },
        transcript: transcript_with("run build"),
        stop: CancellationToken::new(),
    };

    let ending = drive(&mut conv, &mut Plain, &mut DriveState::default()).await;

    assert!(matches!(ending, Ending::Answered(ref text) if text == "Follow-up complete."));
    let sent = model.sent_by("wait");
    let [_, child, inbox] = sent.as_slice() else {
        assert_eq!(sent.len(), 3);
        return;
    };
    assert!(child.messages.iter().any(|message| {
        matches!(message, Message::User { parts }
            if parts.iter().filter_map(Part::as_text).any(|text| text.contains("Child task completed")))
    }));
    assert!(inbox.messages.iter().any(|message| {
        matches!(message, Message::User { parts }
            if parts.iter().filter_map(Part::as_text).any(|text| text.contains("Include the summary")))
    }));
}

#[test]
fn idle_sessions_report_no_pending_work() {
    let sessions = Sessions::default();
    assert!(!sessions.has_pending_work());
}
