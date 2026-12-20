//! A loop's conversation between turns: what a parent sent, what the model
//! said, what the memory checkpoint wrote back; and the loop as `guffbolt`
//! drives it.

use std::borrow::Cow;

use af_wire::activity::{ActivityFrame, ProcessExited, ProcessStarted};
use guffbolt::tools::process::ProcessEvent;
use guffbolt::{
    Call, CallRef, Fitted, Input, Mark, Request, ToolFuture, ToolSpec, Transcript, Window,
};
use tokio_util::sync::CancellationToken;

use super::{EVENT_CHECKPOINT_FAILED, Harness};
use crate::router::Lent;

impl Harness<'_, '_> {
    /// Gives a person's answer to the question the run asked as the asking
    /// call's result. A run restored with no question waiting reads the
    /// answer as the person's next message instead.
    pub(super) fn answered(&mut self, answer: &str) {
        let answer = self.shared.scrub.text(answer).into_owned();
        if self
            .driver
            .resume(&mut self.transcript, answer.clone())
            .is_none()
        {
            self.transcript.push(guffbolt::Message::user(answer));
        }
    }

    /// The messages a person sent the fleet since the root's last
    /// assignment, assigned to this run, each marked with its turn; a stopped
    /// loop is assigned none, and neither is an ask the run's assignment
    /// already answered.
    async fn assign_folded(&mut self, final_check: bool) -> Vec<Input> {
        if !final_check && std::mem::take(&mut self.assignment_answered) {
            return Vec::new();
        }
        let shared = self.shared;
        let mut assigned = tokio::select! {
            biased;
            () = self.stop.cancelled() => return Vec::new(),
            assigned = async {
                if final_check {
                    shared.inbox.assign_final(self.folded_through).await
                } else {
                    shared.inbox.assign(self.folded_through).await
                }
            } => assigned,
        };
        // An inbox that replays a message must not join it twice.
        assigned.retain(|folded| folded.sequence > self.folded_through);
        if let Some(last) = assigned.iter().max_by_key(|folded| folded.sequence) {
            self.folded_through = last.sequence;
            *shared.run.task_source.lock().await = Some(af_wire::run::TaskSource {
                turn_id: last.turn_id.clone(),
                bytes: last.text.len(),
            });
        }
        assigned
            .into_iter()
            .map(|folded| {
                let mark = Mark::new(folded.turn_id.as_str());
                self.folded_inputs.push(crate::engine::FoldRef {
                    turn_id: af_wire::run::CheckpointOperationId(folded.turn_id),
                    sequence: folded.sequence,
                });
                Input::marked(folded.text, mark)
            })
            .collect()
    }

    async fn take_folded(&mut self, final_check: bool) -> Vec<Input> {
        let sent = if self.depth == 0 {
            self.assign_folded(final_check).await
        } else {
            Vec::new()
        };
        let scrub = self.shared.scrub;
        sent.into_iter()
            .map(|Input { text, mark }| Input {
                text: scrub.clean(text).into_inner(),
                mark,
            })
            .collect()
    }

    /// The last folded message a completed model call read, once the loop
    /// answered: every message taken was read by the call that answered,
    /// because an answer is final only when no input arrived while it was
    /// written.
    pub(super) const fn folded_through(&self) -> Option<i64> {
        if self.folded_through > 0 {
            Some(self.folded_through)
        } else {
            None
        }
    }

    /// Writes the memory stored so far back, when any is; a stopped run
    /// does not wait for it. A push that fails is logged and the run goes on:
    /// the push before the report carries every entry again.
    pub(super) async fn checkpoint(&self) {
        let pending = self.shared.run.memory.pending().await;
        if pending.is_empty() {
            return;
        }
        let pushed = tokio::select! {
            biased;
            () = self.stop.cancelled() => return,
            pushed = self.shared.checkpoint.push(pending) => pushed,
        };
        if let Err(failure) = pushed {
            let error_code = failure.code().as_str();
            let run_id = self.shared.run_id;
            let event = EVENT_CHECKPOINT_FAILED;
            tracing::warn!(error_code, run_id, event);
        }
    }
    pub(super) fn emit_started_processes(&self) {
        let (lane_id, role, workspace_mode) = self.lane_identity();
        for started in self.shared.run.sessions.drain_started() {
            let command = self.shared.scrub.clean(started.command_line).into_inner();
            self.shared
                .events
                .emit(ActivityFrame::ProcessStarted(ProcessStarted {
                    process_id: Cow::Owned(started.process_id.get().to_string()),
                    parent_lane_id: Cow::Owned(lane_id.to_owned()),
                    command: Cow::Owned(command),
                    daemon: started.daemon,
                    role: Cow::Owned(role.to_owned()),
                    workspace_mode: Cow::Borrowed(workspace_mode),
                    status: Cow::Borrowed("running"),
                }));
        }
    }

    pub(super) fn emit_process_event(&self, event: &ProcessEvent) {
        let ProcessEvent::Exited {
            process_id,
            daemon,
            exit_kind,
            exit_code,
            elapsed_ms,
            ..
        } = event
        else {
            return;
        };
        let (lane_id, role, workspace_mode) = self.lane_identity();
        let kind = exit_kind.as_str();
        self.shared
            .events
            .emit(ActivityFrame::ProcessExited(ProcessExited {
                process_id: Cow::Owned(process_id.get().to_string()),
                parent_lane_id: Cow::Owned(lane_id.to_owned()),
                exit_code: *exit_code,
                exit_kind: Cow::Borrowed(kind),
                elapsed_ms: *elapsed_ms,
                daemon: *daemon,
                role: Cow::Owned(role.to_owned()),
                workspace_mode: Cow::Borrowed(workspace_mode),
                status: Cow::Borrowed(kind),
            }));
    }

    fn lane_identity(&self) -> (&str, &str, &'static str) {
        self.shared.payload.subagent.as_ref().map_or(
            (self.shared.fleet_id, "root", "root"),
            |sub| {
                (
                    sub.lane_id.as_ref(),
                    sub.role.as_ref(),
                    sub.workspace_mode.as_str(),
                )
            },
        )
    }
}
impl guffbolt::Conversation for Harness<'_, '_> {
    type Failure = af_providers::Error;
    type Model = af_providers::Provider;
    type Observer = Self;

    fn transcript(&mut self) -> &mut Transcript {
        &mut self.transcript
    }

    /// The messages a person sent the root, each marked with its turn and
    /// scrubbed like anything the model wrote. A child's input is its task
    /// and what its parent sent it, which `guffbolt` hands it itself, so a
    /// child takes none of the root's.
    async fn take_input(&mut self) -> Vec<Input> {
        let mut inputs = self.take_folded(false).await;
        if self.depth == 0 {
            self.emit_started_processes();
            for event in self.shared.run.sessions.drain_events() {
                self.emit_process_event(&event);
                let text = guffbolt::format_process_event(&event);
                inputs.push(Input::from(self.shared.scrub.clean(text).into_inner()));
            }
        }
        inputs
    }

    async fn take_final_input(&mut self) -> Vec<Input> {
        self.take_folded(true).await
    }

    /// The window `context` fits for the next call: the last compaction's
    /// notes, the groups that still fit, and the message the loop answers,
    /// which is never compacted. A fit the stop cut short ends the loop
    /// stopped; any other failure fails the run as [`reported`] names it.
    async fn window(&mut self) -> Fitted<af_providers::Error> {
        match self.preflight().await {
            Ok(window) => Fitted::Ready(window),
            Err(_) if self.stop.is_cancelled() => Fitted::Stopped,
            Err(error) => Fitted::Failed(reported(error)),
        }
    }

    fn model(&self) -> &af_providers::Provider {
        self.shared.provider
    }

    /// The loop itself, which logs, counts and traces each turn and keeps
    /// each call in the run's ledger.
    fn observer(&self) -> &Self {
        self
    }

    fn offered(&self) -> Vec<ToolSpec<'_>> {
        self.router.specs()
    }

    fn instructions<'a>(&'a self, request: &Request<'a>) -> Cow<'a, str> {
        let mut instructions = Cow::Borrowed(request.instructions);
        let mut lines = request
            .tools
            .iter()
            .filter_map(|spec| self.router.guidance_for(spec.name))
            .peekable();
        if lines.peek().is_some() {
            let (fixed, blocks) = request
                .instructions
                .split_at_checked(self.shared.guidance_at)
                .unwrap_or((request.instructions, ""));
            let mut text = fixed.to_owned();
            text.push_str("\n\n## Tool guidance");
            for line in lines {
                text.push('\n');
                text.push_str(line);
            }
            text.push_str(blocks);
            instructions = Cow::Owned(self.shared.scrub.clean(text).into_inner());
        }
        if request
            .tools
            .iter()
            .any(|spec| afr_tools::catalog::is_task_tool(spec.name))
            && let Some(context) = self.shared.task_context.as_deref()
        {
            instructions.to_mut().push_str("\n\n");
            instructions.to_mut().push_str(context);
        }
        let browser = request
            .tools
            .iter()
            .any(|spec| afr_tools::catalog::is_browser_tool(spec.name));
        Cow::Owned(crate::prompt::with_browser_line(&instructions, browser))
    }

    /// What the window's estimate measured is what is sent.
    fn request<'a>(&'a self, window: &'a Window, tools: &'a [ToolSpec<'a>]) -> Request<'a> {
        let shared = self.shared;
        Request {
            model: shared.model,
            instructions: &shared.instructions,
            messages: &window.messages,
            tools,
            cache_key: shared.fleet_id,
            max_output_tokens: window.max_output_tokens,
            single_attempt: false,
        }
    }

    /// Lends the call the loop and its place, which a catalog handler is
    /// lent in turn.
    fn dispatch<'a>(&'a self, call: &'a Call, call_ref: &'a CallRef) -> ToolFuture<'a> {
        let lent = Lent {
            harness: self,
            call_ref,
        };
        self.router.dispatch(&call.name, &call.arguments, lent)
    }

    /// What the model said and called, as the transcript keeps it: scrubbed,
    /// so no secret value is ever sent to the model, whoever wrote it.
    fn scrub(&self, text: &mut String, calls: &mut [Call]) {
        let scrub = self.shared.scrub;
        *text = scrub.clean(std::mem::take(text)).into_inner();
        for call in calls {
            call.arguments = scrub
                .clean_json(std::mem::take(&mut call.arguments))
                .into_inner();
        }
    }

    /// The run's token for the root, its own for a child.
    fn stop(&self) -> &CancellationToken {
        &self.stop
    }

    fn silent(&self, cut: bool) -> af_providers::Error {
        af_providers::Error::silent(cut)
    }

    async fn called(&mut self) {
        if self.depth == 0 {
            self.emit_started_processes();
        }
        if self.checkpoints.due() {
            self.checkpoint().await;
        }
    }

    fn has_active_background_work(&self) -> bool {
        self.depth == 0 && self.shared.run.sessions.has_pending_work()
    }

    async fn next_runtime_event(&mut self) -> Option<guffbolt::RuntimeEvent> {
        if self.depth != 0 || !self.shared.run.sessions.has_pending_work() {
            return None;
        }
        tokio::select! {
            biased;
            () = self.shared.inbox.wait_ready() => Some(guffbolt::RuntimeEvent::InboxReady),
            event = self.shared.run.sessions.next_event() => {
                self.emit_process_event(&event);
                let text = guffbolt::format_process_event(&event);
                Some(guffbolt::RuntimeEvent::Process(
                    self.shared.scrub.clean(text).into_inner(),
                ))
            }
        }
    }
}

/// A fit's failure as the run reports it. A provider failure the fit met,
/// such as the summary call's dropped connection or refusal, is that failure,
/// exactly as on any other call; anything else names the context guard that
/// refused, and no connection was lost.
pub(super) fn reported(error: af_context::Error) -> af_providers::Error {
    let reason = error.reason();
    match error.into_boundary() {
        Ok(source) => match source.downcast::<af_providers::Error>() {
            Ok(provider) => *provider,
            Err(other) => af_providers::Error::context(reason, other),
        },
        Err(error) => af_providers::Error::context(error.reason(), error),
    }
}
