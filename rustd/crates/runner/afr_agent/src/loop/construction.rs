//! Root and child state start under the current run's authority.

use super::{EVENT_CHILD_STARTED, Harness, Shared, context, publication};
use crate::{context::Checkpoints, events::Live, offer, prompt::earlier_message, router::Router};
use af_wire::durable_task::DurableTaskTarget;
use af_wire::run::{EarlierCall, Turn};
use af_wire::tool_trace::CALL_ID_SEPARATOR;
use afr_tools::catalog::REQUEST_ACCESS;
use guffbolt::agents::Seat;
use guffbolt::{Call, Message, Replay, Transcript};

/// What opens an earlier call's id, so it never meets an id a provider mints
/// in this run.
const EARLIER_CALL_PREFIX: &str = "earlier_";

impl<'s, 'run> Harness<'s, 'run> {
    /// The run's root loop, over every tool the run was offered, opening
    /// with the fleet's earlier turns and then the event's message; `saved`
    /// is the thread's summary a fleet chat read, which its compactions save.
    pub(super) fn root(
        shared: &'s Shared<'run>,
        opening: Vec<Message>,
        saved: Option<context::Saved>,
    ) -> Self {
        let selection = shared.selection;
        let transcript = if shared.recovered_durable_task.is_some() {
            Transcript::resumed(opening)
        } else {
            Transcript::new(opening)
        };
        let assessed_mark = super::durable_task::AssessedMark::At(
            transcript
                .messages()
                .len()
                .saturating_sub(transcript.group().len()),
        );
        let mut root = Self {
            task: shared.prepared_durable_task.cloned(),
            incorporated_input_sequence: shared
                .recovered_durable_task
                .map_or(0, |recovery| recovery.task.covered_input_sequence),
            reconciled_effect_ordinal: shared
                .recovered_durable_task
                .map_or(0, |recovery| recovery.task.confirmed_effect_watermark),
            confirmed_effect_watermark: shared
                .recovered_durable_task
                .map_or(0, |recovery| recovery.task.confirmed_effect_watermark),
            off_head: false,
            durable_task_report: None,
            assessed_mark,
            shared,
            id: 0,
            child_tools: None,
            depth: 0,
            stop: shared.stop.clone(),
            selection,
            router: Router::new(offer::tools(selection, &shared.backed)),

            live: Live::new(shared.events, shared.scrub, shared.started),
            checkpoints: Checkpoints::new(shared.context),
            context: context::State::new(
                if shared.recovered_durable_task.is_some() || shared.recovered_turn.is_some() {
                    0
                } else {
                    transcript.messages().len().saturating_sub(1)
                },
            ),
            transcript,
            driver: guffbolt::DriveState::default(),
            folded_through: 0,
            folded_inputs: Vec::new(),
            turn_checkpoint: shared.payload.turn_resume.clone(),
            publication: None,
            unconfigured: false,
            assignment_answered: !shared.payload.inputs_waiting,
        };
        root.context.saved = saved;
        if root.task.is_some() {
            root.live.hide_reasoning();
        }
        if root.publication_allowed() {
            root.router.offer(Box::new(publication::Propose));
        } else {
            root.router.hold(Box::new(publication::Propose));
        }
        root.log_publication_offer();
        root
    }

    /// One of a child's turns, over the transcript `guffbolt` keeps for it,
    /// whose input is its task. It holds every tool the run was offered, and
    /// `guffbolt` offers it only those its parent gave it. Its text goes to no
    /// frame: its parent reads it through the call that waits on it. It writes no
    /// checkpoint: the push before the report carries what it stored. It
    /// never publishes, so it holds `propose_change` unoffered.
    pub(crate) fn child(shared: &'s Shared<'run>, seat: Seat) -> Self {
        let Seat {
            id,
            depth,
            stop,
            transcript,
            tools,
        } = seat;
        let run_id = shared.run_id;
        let child_id = id;
        let event = EVENT_CHILD_STARTED;
        tracing::info!(run_id, child_id, depth, event);
        let selection = shared.selection;
        let mut child = Self {
            task: None,
            incorporated_input_sequence: 0,
            reconciled_effect_ordinal: 0,
            confirmed_effect_watermark: 0,
            off_head: false,
            durable_task_report: None,
            assessed_mark: super::durable_task::AssessedMark::At(0),
            shared,
            id,
            child_tools: Some(tools),
            depth,
            stop,
            selection,
            router: Router::new(offer::tools(selection, &shared.backed)),

            live: Live::silent(shared.scrub, shared.started),
            checkpoints: Checkpoints::never(),
            context: context::State::new(0),
            driver: guffbolt::DriveState::default(),
            transcript,
            folded_through: 0,
            folded_inputs: Vec::new(),
            turn_checkpoint: None,
            publication: None,
            unconfigured: false,
            assignment_answered: false,
        };
        child.router.hold(Box::new(publication::Propose));
        child
    }
}

impl Harness<'_, '_> {
    /// Logs whether the root may publish for its task, and what withheld the
    /// tool when it may not. A run with no task logs nothing.
    fn log_publication_offer(&self) {
        let Some(task) = self
            .task
            .as_ref()
            .and_then(|prepared| prepared.inputs.current_durable_task.as_ref())
        else {
            return;
        };
        let target_kind = match task.target {
            DurableTaskTarget::ExistingPr { .. } => "existing_pr",
            DurableTaskTarget::ApiOnly => "api_only",
        };
        let offered = self.publication_allowed();
        let withheld_by = match (offered, &task.target) {
            (true, _) => None,
            (false, DurableTaskTarget::ApiOnly) => Some("api_only"),
            (false, DurableTaskTarget::ExistingPr { .. }) => Some("no_shell"),
        };
        let durable_task_id: &str = task.durable_task_id.as_ref();
        tracing::info!(
            event = "task_publication_offered",
            durable_task_id,
            offered,
            target_kind,
            withheld_by,
        );
    }
}

/// Whether `turn`'s last call asked for access, so its result carries the
/// person's decision.
fn ends_at_access_call(turn: &Turn<'_>) -> bool {
    let asked = |call: &EarlierCall<'_>| call.tool == REQUEST_ACCESS.name();
    turn.calls.last().is_some_and(asked)
}

/// The root's opening ahead of the event's message: the thread's saved
/// summary when `saved` holds one, then each earlier turn it does not cover.
/// A turn is what was asked, each call its run made and what came back, and
/// what was answered. The calls are tool steps when `calls` says the run is
/// offered tools; otherwise they open the answer as text
/// ([`earlier_call_text`]). Every text passes `scrub`: a secret said in an
/// earlier turn is still a secret.
/// `saved` learns where each turn sits.
///
/// When the run `answered` the last turn's access call, that turn ends at the
/// call's result, which carries the decision, as a restored run's transcript
/// does: no answer text follows it. A refused read's result carries none, so
/// its turn keeps its answer and the person's decision follows as a message.
///
/// # Errors
/// The saved summary cannot be quoted.
pub(super) fn opening(
    scrub: &af_secrets::Scrub,
    mut saved: Option<&mut context::Saved>,
    history: &[Turn<'_>],
    calls: bool,
    image_input: bool,
    answered: bool,
) -> crate::error::Result<Vec<Message>> {
    let mut messages = Vec::new();
    if let Some(summary) = saved.as_deref().and_then(context::Saved::summary) {
        messages.push(Message::User(summary.context()?));
    }
    let asking = history.len().checked_sub(1);
    for (index, turn) in history.iter().enumerate() {
        if saved.as_deref().is_some_and(|kept| kept.covers(turn)) {
            continue;
        }
        let ends_at_call = answered && calls && Some(index) == asking && ends_at_access_call(turn);
        let start = messages.len();
        let text = scrub.clean(earlier_message(turn)).into_inner();
        let images = if image_input {
            super::message_images::decode(&turn.images)?
        } else {
            Vec::new()
        };
        messages.push(Message::user_with_images(text, images));
        let mut answer = String::new();
        for call in &turn.calls {
            if calls {
                messages.extend(earlier_call(scrub, call));
            } else {
                answer.push_str(&earlier_call_text(scrub, call));
                answer.push_str("\n\n");
            }
        }
        if !ends_at_call {
            answer.push_str(&scrub.clean(turn.answer.to_string()).into_inner());
            messages.push(Message::Assistant {
                text: answer,
                calls: Vec::new(),
                replay: Replay::default(),
            });
        }
        if let Some(kept) = saved.as_deref_mut() {
            kept.placed(turn.sequence, start..messages.len());
        }
    }
    Ok(messages)
}

/// One earlier call as text, for a run that declares no tools: a provider can
/// refuse tool blocks in a request that declares no tools, and the model still
/// reads what the call took and returned.
fn earlier_call_text(scrub: &af_secrets::Scrub, call: &EarlierCall<'_>) -> String {
    let arguments = scrub
        .clean_json(serde_json::Value::Object(call.arguments.clone()))
        .into_inner();
    let listed = arguments.as_object().map_or_else(String::new, |fields| {
        fields
            .iter()
            .map(|(key, value)| format!("{key}={value}"))
            .collect::<Vec<_>>()
            .join(", ")
    });
    let mut text = format!("[Assistant tool calls]: {}({listed})", call.tool);
    if !call.output.is_empty() {
        text.push_str("\n\n[Tool result]: ");
        text.push_str(&call.output);
    }
    scrub.clean(text).into_inner()
}

/// One earlier call as `guffbolt` keeps a call: the step that made it, then
/// its result, under an id the provider accepts, made from the thread's
/// `{fence}:{n}`, which is unique in the fleet's thread.
fn earlier_call(scrub: &af_secrets::Scrub, call: &EarlierCall<'_>) -> [Message; 2] {
    let id = format!(
        "{EARLIER_CALL_PREFIX}{}",
        call.call_id.replace(CALL_ID_SEPARATOR, "_")
    );
    let arguments = scrub
        .clean_json(serde_json::Value::Object(call.arguments.clone()))
        .into_inner();
    [
        Message::Assistant {
            text: String::new(),
            calls: vec![Call {
                id: id.clone(),
                name: call.tool.to_string(),
                arguments,
            }],
            replay: Replay::default(),
        },
        Message::ToolResult {
            call_id: id,
            output: scrub.clean(call.output.to_string()).into_inner(),
            image: None,
        },
    ]
}
