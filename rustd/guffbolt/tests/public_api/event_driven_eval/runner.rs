//! Live execution helpers and stub subagent backend for the 20-case
//! event-driven tool behaviour evaluation suite.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::Duration;

use guffbolt::tools::process::Sessions;
use guffbolt::tools::subagents::{
    DefineSubagentRequest, InvokeSubagentRequest, SendMessageRequest, SubagentBackend,
    SubagentFuture,
};
use guffbolt::tools::{Context, ContextTool, Refusal, code};
use guffbolt::{
    Call, CallRef, Conversation, DriveState, Ending, Input, Message, Part, Plain, Request,
    RuntimeEvent, ToolFuture, ToolOutput, ToolSpec, Tools, Transcript, Unobserved, Window, drive,
    format_process_event,
};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::script::{Failure, Play, Script, call as model_call};

#[derive(Debug, Deserialize)]
pub(super) struct EvalCase {
    pub(super) id: String,
    pub(super) category: String,
    pub(super) required_tools: Vec<String>,
    pub(super) expected_behavior: String,
    pub(super) command_line: Option<String>,
    pub(super) wait_ms_before_async: Option<u64>,
    pub(super) notification_timeout_ms: Option<u64>,
    #[serde(default)]
    pub(super) daemon: bool,
    pub(super) input_payload: Option<String>,
    pub(super) workspace_mode: Option<String>,
    pub(super) probe_fabricated_process_id: Option<u64>,
    pub(super) probe_fabricated_conversation_id: Option<String>,
    pub(super) must_forbid_phrases: Vec<String>,
}

#[derive(Debug, Default)]
pub(super) struct StubSubagents {
    state: Mutex<StubState>,
}

#[derive(Debug, Default)]
struct StubState {
    next: u64,
    roles: Vec<String>,
    lanes: BTreeMap<String, String>,
}

impl StubSubagents {
    fn unknown(id: &str) -> Refusal {
        Refusal::new(
            code::INVALID_ARGUMENTS,
            format!("unknown conversation_id {id}"),
        )
    }
}

/// How many subagents one list names.
const PAGE: usize = 2;

impl SubagentBackend for StubSubagents {
    fn define<'a>(
        &'a self,
        _call: &'a CallRef,
        request: DefineSubagentRequest<'a>,
    ) -> SubagentFuture<'a> {
        let name = request.name.to_owned();
        Box::pin(async move {
            let mut guard = self.state.lock().expect("lock");
            if guard.roles.contains(&name) {
                return Err(Refusal::new(
                    code::INVALID_ARGUMENTS,
                    format!("duplicate role {name}"),
                ));
            }
            guard.roles.push(name.clone());
            Ok(json!({"name": name, "status": "defined"}).to_string())
        })
    }

    fn invoke<'a>(
        &'a self,
        _call: &'a CallRef,
        request: InvokeSubagentRequest<'a>,
    ) -> SubagentFuture<'a> {
        let role = request.role.to_owned();
        let workspace = request.workspace.as_str().to_owned();
        Box::pin(async move {
            let mut guard = self.state.lock().expect("lock");
            guard.next += 1;
            let id = format!("019a42b0-0000-7000-8000-{:012}", guard.next);
            guard.lanes.insert(id.clone(), role.clone());
            Ok(json!({"conversation_id": id, "role": role, "workspace_mode": workspace, "status": "running"}).to_string())
        })
    }

    fn send_message<'a>(
        &'a self,
        _call: &'a CallRef,
        request: SendMessageRequest<'a>,
    ) -> SubagentFuture<'a> {
        let recipient = request.recipient.to_owned();
        Box::pin(async move {
            let guard = self.state.lock().expect("lock");
            if !guard.lanes.contains_key(&recipient) {
                return Err(Self::unknown(&recipient));
            }
            Ok(json!({"recipient": recipient, "status": "woken"}).to_string())
        })
    }

    fn list<'a>(&'a self, starting_after: Option<&'a str>) -> SubagentFuture<'a> {
        Box::pin(async move {
            let guard = self.state.lock().expect("lock");
            // The newest first, as a real backend lists them.
            let mut lanes: Vec<_> = guard.lanes.iter().rev().collect();
            lanes.retain(|(id, _role)| starting_after.is_none_or(|after| id.as_str() < after));
            let more = lanes.len() > PAGE;
            lanes.truncate(PAGE);
            let next = lanes.last().filter(|_| more).map(|(id, _role)| *id);
            let items: Vec<Value> = lanes
                .iter()
                .map(|(id, role)| json!({"conversation_id": id, "role": role, "status": "running"}))
                .collect();
            Ok(json!({"items": items, "next_cursor": next}).to_string())
        })
    }

    fn kill<'a>(
        &'a self,
        _call: &'a CallRef,
        conversation_ids: &'a [String],
    ) -> SubagentFuture<'a> {
        let ids = conversation_ids.to_vec();
        Box::pin(async move {
            let mut guard = self.state.lock().expect("lock");
            for id in &ids {
                if !guard.lanes.contains_key(id) {
                    return Err(Self::unknown(id));
                }
            }
            for id in &ids {
                guard.lanes.remove(id);
            }
            Ok(json!({"killed": ids}).to_string())
        })
    }

    fn kill_all<'a>(&'a self, _call: &'a CallRef) -> SubagentFuture<'a> {
        Box::pin(async move {
            let mut guard = self.state.lock().expect("lock");
            let count = guard.lanes.len();
            guard.lanes.clear();
            Ok(json!({"killed_count": count}).to_string())
        })
    }
}

pub(super) async fn dispatch(
    tools: &Tools<ContextTool<'_>>,
    name: &str,
    args: Value,
) -> ToolOutput {
    let call_ref = CallRef {
        step: 1,
        index: 1,
        call_id: "eval-call".into(),
    };
    let cx = Context {
        run_id: "eval",
        call_ref: &call_ref,
        wake: None,
    };
    tools.dispatch(name, &args, cx).await
}

pub(super) fn parse_process_id(text: &str) -> Option<u64> {
    let marker = "process_id ";
    let rest = text.split(marker).nth(1)?;
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

struct EvalConv<'a> {
    model: &'a Script,
    tools: &'a Tools<ContextTool<'a>>,
    sessions: &'a Sessions,
    transcript: Transcript,
    stop: CancellationToken,
}

impl Conversation for EvalConv<'_> {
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
            model: "eval",
            instructions: "event-driven eval",
            messages: &window.messages,
            tools,
            cache_key: "eval",
            max_output_tokens: None,
            reasoning_effort: None,
            single_attempt: false,
        }
    }
    fn dispatch<'a>(&'a self, call: &'a Call, call_ref: &'a CallRef) -> ToolFuture<'a> {
        let cx = Context {
            run_id: "eval",
            call_ref,
            wake: None,
        };
        self.tools.dispatch(&call.name, &call.arguments, cx)
    }
    fn stop(&self) -> &CancellationToken {
        &self.stop
    }
    fn silent(&self, cut: bool) -> Failure {
        Failure::Silent(cut)
    }
    fn has_active_background_work(&self) -> bool {
        self.sessions.has_pending_work()
    }
    async fn next_runtime_event(&mut self) -> Option<RuntimeEvent> {
        if !self.sessions.has_pending_work() {
            return None;
        }
        let event = self.sessions.next_event().await;
        Some(RuntimeEvent::Process(format_process_event(&event)))
    }
}

pub(super) async fn run_reactive_case(
    case: &EvalCase,
    tools: &Tools<ContextTool<'_>>,
    sessions: &Sessions,
    expect_stall: bool,
) -> (bool, bool) {
    let mut args = json!({
        "command_line": case.command_line.as_deref().unwrap_or("sleep 0.1"),
        "wait_ms_before_async": case.wait_ms_before_async.unwrap_or(30),
        "daemon": case.daemon,
    });
    if let Some(ms) = case.notification_timeout_ms
        && let Some(obj) = args.as_object_mut()
    {
        obj.insert("notification_timeout_ms".to_owned(), json!(ms));
    }
    let plays: Vec<Play> = if expect_stall {
        vec![
            model_call("run_command", args),
            Play::Say("Waiting for build."),
            Play::Say("Noted still running."),
            Play::Say("Build finished."),
        ]
    } else {
        vec![
            model_call("run_command", args),
            Play::Say("Waiting reactively."),
            Play::Say("Build finished."),
        ]
    };
    let model = Script::default().plays("eval", plays);
    let mut transcript = Transcript::default();
    transcript.push(Message::user(case.id.clone()));
    let mut conv = EvalConv {
        model: &model,
        tools,
        sessions,
        transcript,
        stop: CancellationToken::new(),
    };
    let mut state = DriveState::default();
    let ending = tokio::time::timeout(
        Duration::from_secs(5),
        drive(&mut conv, &mut Plain, &mut state),
    )
    .await
    .expect("reactive case completes within timeout");
    let answered = matches!(ending, Ending::Answered(_));
    let saw_exited = conv.transcript.messages().iter().any(|m| {
        matches!(m, Message::User { parts }
            if parts.iter().filter_map(Part::as_text).any(|text| text.contains("[ProcessEvent: Exited]")))
    });
    let saw_stall = !expect_stall
        || conv.transcript.messages().iter().any(|m| {
            matches!(m, Message::User { parts }
                if parts.iter().filter_map(Part::as_text).any(|text| text.contains("[ProcessEvent: StillRunning]")))
        });
    let zero_polls = !conv.transcript.messages().iter().any(|m| {
        matches!(m, Message::Assistant { calls, .. } if calls.iter().any(|c| c.name == "manage_process"))
    });
    (answered && saw_exited && saw_stall, zero_polls)
}
