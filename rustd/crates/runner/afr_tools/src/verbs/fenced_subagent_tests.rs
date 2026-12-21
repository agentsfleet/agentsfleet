//! Unit coverage for `SubagentBackend` on [`super::super::Fenced`].
#![expect(
    clippy::expect_used,
    reason = "test module: unmet assertions fail loudly"
)]

use std::collections::VecDeque;
use std::sync::Mutex;

use af_wire::subagent_verb::{SubagentKillResponse, WorkspaceMode};
use guffbolt::CallRef;
use guffbolt::tools::subagents::{
    DefineSubagentRequest, InvokeSubagentRequest, SendMessageRequest, SubagentBackend as _,
    SubagentWorkspaceMode,
};

use super::super::Fenced;
use crate::runtime::ToolErrorCode;
use crate::testing::run_with;
use crate::verbs::{RunVerbs, ScheduleCall, SubagentCall, Unanswered};

const CHILD_A: &str = "0199a0b0-0000-7000-8000-0000000000a1";
const CHILD_B: &str = "0199a0b0-0000-7000-8000-0000000000a2";

#[derive(Debug, PartialEq, Eq)]
enum SeenSubagent {
    Define {
        name: String,
        description: String,
        system_prompt: String,
        write_tools: bool,
        mcp_tools: bool,
        subagent_tools: bool,
    },
    Invoke {
        type_name: String,
        role: String,
        prompt: String,
        model: Option<String>,
        workspace: WorkspaceMode,
    },
    Send {
        recipient: String,
        message: String,
    },
    List,
    Kill(String),
    KillAll,
}

#[derive(Debug)]
struct SubagentStub {
    seen: Mutex<Vec<SeenSubagent>>,
    replies: Mutex<VecDeque<Result<String, Unanswered>>>,
}

impl SubagentStub {
    fn new(replies: Vec<Result<String, Unanswered>>) -> Self {
        Self {
            seen: Mutex::new(Vec::new()),
            replies: Mutex::new(VecDeque::from(replies)),
        }
    }

    fn seen(&self) -> Vec<SeenSubagent> {
        self.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .drain(..)
            .collect()
    }
}

#[async_trait::async_trait]
impl RunVerbs for SubagentStub {
    async fn schedules(&self, _: ScheduleCall<'_>) -> Result<String, Unanswered> {
        Err(Unanswered::Unreachable)
    }

    async fn message(&self, _: u64, _: &str, _: Option<&str>) -> Result<bool, Unanswered> {
        Err(Unanswered::Unreachable)
    }

    async fn subagents(&self, call: SubagentCall<'_>) -> Result<String, Unanswered> {
        let recorded = match call {
            SubagentCall::Define {
                name,
                description,
                system_prompt,
                write_tools,
                mcp_tools,
                subagent_tools,
                ..
            } => SeenSubagent::Define {
                name: name.to_owned(),
                description: description.to_owned(),
                system_prompt: system_prompt.to_owned(),
                write_tools,
                mcp_tools,
                subagent_tools,
            },
            SubagentCall::Invoke {
                type_name,
                role,
                prompt,
                model,
                workspace,
                ..
            } => SeenSubagent::Invoke {
                type_name: type_name.to_owned(),
                role: role.to_owned(),
                prompt: prompt.to_owned(),
                model: model.map(str::to_owned),
                workspace,
            },
            SubagentCall::SendMessage {
                recipient_lane_id,
                message,
                ..
            } => SeenSubagent::Send {
                recipient: recipient_lane_id.as_str().to_owned(),
                message: message.to_owned(),
            },
            SubagentCall::List => SeenSubagent::List,
            SubagentCall::Kill { child_id } => SeenSubagent::Kill(child_id.as_str().to_owned()),
            SubagentCall::KillAll => SeenSubagent::KillAll,
        };
        self.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(recorded);
        self.replies
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .pop_front()
            .unwrap_or_else(|| Ok("{}".to_owned()))
    }
}

fn open_call(run: &crate::run::Run<'_>, id: &str, number: u64) -> CallRef {
    run.calls.open(id, number);
    CallRef {
        step: 1,
        index: 0,
        call_id: id.to_owned(),
    }
}

#[tokio::test]
async fn fenced_subagent_backend_forwards_define_invoke_send_and_list() {
    let stub = SubagentStub::new(vec![
        Ok(r#"{"name":"auditor"}"#.to_owned()),
        Ok(r#"{"id":"1"}"#.to_owned()),
        Ok(r#"{"id":"2"}"#.to_owned()),
        Ok(r#"{"id":"3"}"#.to_owned()),
        Ok(r#"{"delivered":true}"#.to_owned()),
        Ok(r#"{"subagents":[]}"#.to_owned()),
    ]);
    let run = run_with(&stub);
    let fenced = Fenced::new(&run);
    let call = open_call(&run, "sub-1", 1);

    let defined = fenced
        .define(
            &call,
            DefineSubagentRequest {
                name: "auditor",
                description: "checks code",
                system_prompt: "be thorough",
                write_tools: true,
                mcp_tools: false,
                subagent_tools: true,
            },
        )
        .await;
    assert_eq!(defined.as_deref(), Ok(r#"{"name":"auditor"}"#));

    for (mode, expected) in [
        (SubagentWorkspaceMode::Inherit, WorkspaceMode::Inherit),
        (SubagentWorkspaceMode::Share, WorkspaceMode::Share),
        (SubagentWorkspaceMode::Branch, WorkspaceMode::Branch),
    ] {
        let invoked = fenced
            .invoke(
                &call,
                InvokeSubagentRequest {
                    type_name: "auditor",
                    role: "Reviewer",
                    prompt: "audit crate",
                    model: Some("fast"),
                    workspace: mode,
                },
            )
            .await;
        assert!(invoked.is_ok(), "{expected:?}: {invoked:?}");
    }

    let sent = fenced
        .send_message(
            &call,
            SendMessageRequest {
                recipient: CHILD_A,
                message: "status?",
            },
        )
        .await;
    assert_eq!(sent.as_deref(), Ok(r#"{"delivered":true}"#));

    let bad_send = fenced
        .send_message(
            &call,
            SendMessageRequest {
                recipient: "not-a-uuid",
                message: "nope",
            },
        )
        .await
        .expect_err("malformed recipient rejected");
    assert_eq!(bad_send.code, ToolErrorCode::InvalidArguments.into());

    assert_eq!(fenced.list().await.as_deref(), Ok(r#"{"subagents":[]}"#));
    assert!(stub.seen().contains(&SeenSubagent::List));
}

#[tokio::test]
async fn fenced_subagent_backend_aggregates_kills_and_default_verb_refuses() {
    let kill_a = serde_json::to_string(&SubagentKillResponse {
        cancelled_count: 1,
        cancelled_ids: vec![CHILD_A.to_owned()],
    })
    .unwrap_or_default();
    let kill_b = serde_json::to_string(&SubagentKillResponse {
        cancelled_count: 1,
        cancelled_ids: vec![CHILD_B.to_owned()],
    })
    .unwrap_or_default();
    let stub = SubagentStub::new(vec![
        Ok(kill_a.clone()),
        Ok(kill_a),
        Ok(kill_b),
        Ok("not-json".to_owned()),
        Ok(r#"{"cancelled_count":2,"cancelled_ids":[]}"#.to_owned()),
        Err(Unanswered::Unreachable),
    ]);
    let run = run_with(&stub);
    let fenced = Fenced::new(&run);
    let call = open_call(&run, "sub-2", 2);

    let _single = fenced
        .kill(&call, &[CHILD_A.to_owned()])
        .await
        .expect("single kill succeeds");

    let multi = fenced
        .kill(&call, &[CHILD_A.to_owned(), CHILD_B.to_owned()])
        .await
        .expect("multi-kill aggregates cancelled ids");
    let parsed: SubagentKillResponse = serde_json::from_str(&multi).expect("valid summary json");
    assert_eq!(parsed.cancelled_count, 2);
    assert_eq!(parsed.cancelled_ids, vec![CHILD_A, CHILD_B]);

    let non_json = fenced
        .kill(&call, &[CHILD_A.to_owned(), CHILD_B.to_owned()])
        .await
        .expect("non-json child kill reply skipped cleanly");
    assert!(non_json.contains("\"cancelled_count\":0"));

    let bad_kill = fenced
        .kill(&call, &["bad-id".to_owned()])
        .await
        .expect_err("malformed child id rejected");
    assert_eq!(bad_kill.code, ToolErrorCode::InvalidArguments.into());

    let unreachable = fenced
        .kill_all(&call)
        .await
        .expect_err("propagates unreachable");
    assert_eq!(
        unreachable.code,
        ToolErrorCode::AgentsfleetdUnreachable.into()
    );
    assert!(stub.seen().contains(&SeenSubagent::KillAll));
    assert!(matches!(
        MinimalVerbs.subagents(SubagentCall::List).await,
        Err(Unanswered::Refused(None))
    ));
}

#[derive(Debug)]
struct MinimalVerbs;

#[async_trait::async_trait]
impl RunVerbs for MinimalVerbs {
    async fn schedules(&self, _: ScheduleCall<'_>) -> Result<String, Unanswered> {
        Err(Unanswered::Unreachable)
    }
    async fn message(&self, _: u64, _: &str, _: Option<&str>) -> Result<bool, Unanswered> {
        Err(Unanswered::Unreachable)
    }
}
