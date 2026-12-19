//! `agentsfleetd` as the run's timer scheduler and channel: `guffbolt`'s
//! unified `schedule` tool and `message`, built over the run's verbs.
//!
//! ```text
//!  schedule ─► guffbolt::Scheduler ─┐
//!  message ──► guffbolt::Channel ───┴─► Fenced ─► RunVerbs ─► agentsfleetd
//! ```
//!
//! Each call validates any timer identifier before it reaches a path, masks
//! prompts and messages for every token the run minted before they leave the
//! runner, and hands `agentsfleetd`'s answer back as it came.

use af_core::id::Uuid7;
use af_wire::schedule_verb::TimerCancelCondition;
use af_wire::subagent_verb::{SubagentKillResponse, WorkspaceMode};
use guffbolt::CallRef;
use guffbolt::tools::Refusal;
use guffbolt::tools::message::{Channel, ChannelFuture, Posted};
use guffbolt::tools::schedule::{ScheduleFuture, Scheduler, TimerCondition, TimerRequest};
use guffbolt::tools::subagents::{
    DefineSubagentRequest, InvokeSubagentRequest, SendMessageRequest, SubagentBackend,
    SubagentFuture, SubagentWorkspaceMode,
};

use super::{ScheduleCall, SubagentCall, Unanswered};
use crate::egress;
use crate::run::Run;
use crate::runtime::ToolErrorCode;

/// What a call the run's ledger never numbered reads back: its effect has no
/// item to land once under.
const DETAIL_UNNUMBERED: &str = "the call has no number in its run, so its effect cannot be keyed";

/// What a timer id that is not a `UUIDv7` reads back.
const DETAIL_TIMER_ID: &str = "timer_id must be a timer's UUIDv7, as schedule list names it";

/// What a `cancel_sender_id` that is not a `UUIDv7` reads back.
const DETAIL_SENDER_ID: &str = "cancel_sender_id must be a valid UUIDv7";

/// What a subagent conversation id that is not a `UUIDv7` reads back.
const DETAIL_CONVERSATION_ID: &str =
    "conversation_id must be a valid UUIDv7 returned by invoke_subagent or manage_subagents";

/// The run's verbs, as its scheduler and its channel.
#[derive(Debug, Clone, Copy)]
pub struct Fenced<'b, 'run> {
    run: &'b Run<'run>,
}

impl<'b, 'run> Fenced<'b, 'run> {
    /// The verbs of `run`, masked by its guard.
    #[must_use]
    pub const fn new(run: &'b Run<'run>) -> Self {
        Self { run }
    }

    /// `text`, masked for every token the run minted.
    async fn masked(self, text: &str) -> String {
        egress::masked(self.run, text.to_owned()).await
    }

    /// The number the run's ledger gave `call`, which names its item.
    fn number(self, call: &CallRef) -> Result<u64, Refusal> {
        self.run.calls.of(&call.call_id).ok_or_else(|| {
            Refusal::new(ToolErrorCode::AgentsfleetdRefused.into(), DETAIL_UNNUMBERED)
        })
    }

    /// Sends `call` and answers the reply body, or the refusal with its code.
    async fn schedules(self, call: ScheduleCall<'_>) -> Result<String, Refusal> {
        self.run.verbs.schedules(call).await.map_err(refusal)
    }

    /// Sends a push notification through the daemon, masking `message` and
    /// `title` before they leave the runner.
    pub(crate) async fn send_notification(
        self,
        call: &CallRef,
        message: &str,
        title: Option<&str>,
        priority: af_wire::notify::NotifyPriority,
    ) -> Result<bool, Refusal> {
        let call_number = self.number(call)?;
        let message = self.masked(message).await;
        let title = match title {
            Some(text) => Some(self.masked(text).await),
            None => None,
        };
        self.run
            .verbs
            .notify(call_number, &message, title.as_deref(), priority)
            .await
            .map_err(refusal)
    }
}

/// What `agentsfleetd` did not do, as the model reads it.
fn refusal(unanswered: Unanswered) -> Refusal {
    Refusal::new(unanswered.tool_code().into(), unanswered.detail())
}

/// The timer `raw` names, proved a `UUIDv7` before it can reach a path.
fn parse_timer_id(raw: &str) -> Result<Uuid7, Refusal> {
    Uuid7::parse(raw)
        .map_err(|_shape| Refusal::new(ToolErrorCode::InvalidArguments.into(), DETAIL_TIMER_ID))
}

fn wire_condition(condition: TimerCondition) -> TimerCancelCondition {
    match condition {
        TimerCondition::Never => TimerCancelCondition::Never,
        TimerCondition::Any => TimerCancelCondition::Any,
        TimerCondition::Sender => TimerCancelCondition::Sender,
    }
}

impl Scheduler for Fenced<'_, '_> {
    fn create<'a>(&'a self, call: &'a CallRef, request: TimerRequest<'a>) -> ScheduleFuture<'a> {
        Box::pin(async move {
            let call_number = self.number(call)?;
            if let Some(sender_id) = request.cancel_sender_id
                && Uuid7::parse(sender_id).is_err()
            {
                return Err(Refusal::new(
                    ToolErrorCode::InvalidArguments.into(),
                    DETAIL_SENDER_ID,
                ));
            }
            let prompt = self.masked(request.prompt).await;
            let call = ScheduleCall::Create {
                call_number,
                prompt: &prompt,
                duration_seconds: request.duration_seconds,
                timer_condition: request.timer_condition.map(wire_condition),
                cancel_sender_id: request.cancel_sender_id,
                cron_expression: request.cron_expression,
                timezone: request.timezone,
                exact_timing: request.exact_timing,
                max_iterations: request.max_iterations,
                daemon: request.persistent,
            };
            self.schedules(call).await
        })
    }

    fn list(&self) -> ScheduleFuture<'_> {
        Box::pin(self.schedules(ScheduleCall::List))
    }

    fn cancel<'a>(&'a self, _call: &'a CallRef, timer_id: &'a str) -> ScheduleFuture<'a> {
        Box::pin(async move {
            let parsed = parse_timer_id(timer_id)?;
            self.schedules(ScheduleCall::Cancel { timer_id: &parsed })
                .await
        })
    }
}

impl Channel for Fenced<'_, '_> {
    fn post<'a>(&'a self, call: &'a CallRef, text: &'a str) -> ChannelFuture<'a> {
        Box::pin(async move {
            let call_number = self.number(call)?;
            let text = self.masked(text).await;
            match self.run.verbs.message(call_number, &text).await {
                Ok(true) => Ok(Posted::Delivered),
                Ok(false) => Ok(Posted::NotTaken),
                Err(unanswered) => Err(refusal(unanswered)),
            }
        })
    }
}

fn wire_workspace(mode: SubagentWorkspaceMode) -> WorkspaceMode {
    match mode {
        SubagentWorkspaceMode::Inherit => WorkspaceMode::Inherit,
        SubagentWorkspaceMode::Share => WorkspaceMode::Share,
        SubagentWorkspaceMode::Branch => WorkspaceMode::Branch,
    }
}

fn parse_conversation_id(raw: &str) -> Result<Uuid7, Refusal> {
    Uuid7::parse(raw).map_err(|_shape| {
        Refusal::new(
            ToolErrorCode::InvalidArguments.into(),
            DETAIL_CONVERSATION_ID,
        )
    })
}

impl SubagentBackend for Fenced<'_, '_> {
    fn define<'a>(
        &'a self,
        call: &'a CallRef,
        request: DefineSubagentRequest<'a>,
    ) -> SubagentFuture<'a> {
        Box::pin(async move {
            let call_number = self.number(call)?;
            let name = self.masked(request.name).await;
            let description = self.masked(request.description).await;
            let system_prompt = self.masked(request.system_prompt).await;
            self.run
                .verbs
                .subagents(SubagentCall::Define {
                    call_number,
                    name: &name,
                    description: &description,
                    system_prompt: &system_prompt,
                    write_tools: request.write_tools,
                    mcp_tools: request.mcp_tools,
                    subagent_tools: request.subagent_tools,
                })
                .await
                .map_err(refusal)
        })
    }

    fn invoke<'a>(
        &'a self,
        call: &'a CallRef,
        request: InvokeSubagentRequest<'a>,
    ) -> SubagentFuture<'a> {
        Box::pin(async move {
            let call_number = self.number(call)?;
            let role = self.masked(request.role).await;
            let prompt = self.masked(request.prompt).await;
            self.run
                .verbs
                .subagents(SubagentCall::Invoke {
                    call_number,
                    type_name: request.type_name,
                    role: &role,
                    prompt: &prompt,
                    model: request.model,
                    workspace: wire_workspace(request.workspace),
                })
                .await
                .map_err(refusal)
        })
    }

    fn send_message<'a>(
        &'a self,
        call: &'a CallRef,
        request: SendMessageRequest<'a>,
    ) -> SubagentFuture<'a> {
        Box::pin(async move {
            let call_number = self.number(call)?;
            let recipient = parse_conversation_id(request.recipient)?;
            let message = self.masked(request.message).await;
            self.run
                .verbs
                .subagents(SubagentCall::SendMessage {
                    call_number,
                    recipient_lane_id: &recipient,
                    message: &message,
                })
                .await
                .map_err(refusal)
        })
    }

    fn list(&self) -> SubagentFuture<'_> {
        Box::pin(async move {
            self.run
                .verbs
                .subagents(SubagentCall::List)
                .await
                .map_err(refusal)
        })
    }

    fn kill<'a>(
        &'a self,
        _call: &'a CallRef,
        conversation_ids: &'a [String],
    ) -> SubagentFuture<'a> {
        Box::pin(async move {
            let mut parsed = Vec::with_capacity(conversation_ids.len());
            for raw in conversation_ids {
                parsed.push(parse_conversation_id(raw)?);
            }
            if let [only] = parsed.as_slice() {
                return self
                    .run
                    .verbs
                    .subagents(SubagentCall::Kill { child_id: only })
                    .await
                    .map_err(refusal);
            }
            let mut cancelled_ids = Vec::new();
            for child_id in &parsed {
                let body = self
                    .run
                    .verbs
                    .subagents(SubagentCall::Kill { child_id })
                    .await
                    .map_err(refusal)?;
                match serde_json::from_str::<SubagentKillResponse>(&body) {
                    Ok(resp) => cancelled_ids.extend(resp.cancelled_ids),
                    Err(err) => {
                        let (error_code, reason, event) = (
                            af_core::error_code::INTERNAL_OPERATION_FAILED.as_str(),
                            err.to_string(),
                            "subagent_kill_response_unreadable",
                        );
                        tracing::warn!(event, error_code, reason);
                    }
                }
            }
            let summary = SubagentKillResponse {
                cancelled_count: u64::try_from(cancelled_ids.len()).unwrap_or(u64::MAX),
                cancelled_ids,
            };
            Ok(serde_json::to_string(&summary).unwrap_or_else(|_| "{}".to_owned()))
        })
    }

    fn kill_all<'a>(&'a self, _call: &'a CallRef) -> SubagentFuture<'a> {
        Box::pin(async move {
            self.run
                .verbs
                .subagents(SubagentCall::KillAll)
                .await
                .map_err(refusal)
        })
    }
}

#[cfg(test)]
#[path = "fenced_tests.rs"]
mod tests;
