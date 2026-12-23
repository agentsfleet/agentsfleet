//! A child whose own command runs on in the background: its turn waits for
//! the command, as the root's does, before it answers.

use std::future::ready;

use guffbolt::agents::{Children, Raise, Seat};
use guffbolt::{
    Call, CallRef, Conversation, Input, Request, RuntimeEvent, ToolFuture, ToolSpec, Transcript,
    Unobserved, Window, drive,
};
use tokio_util::sync::CancellationToken;

use super::*;
use crate::family::Chat;
use crate::script::Failure;

/// A run each of whose children has one background command, which ends once
/// the child waits for it.
struct Patient<'t>(Family<'t>);

/// A child's conversation, and its command's end until it is told.
struct Commanding<'f, 't> {
    chat: Chat<'f, 't>,
    ended: Option<RuntimeEvent>,
}

impl<'t> Raise for Patient<'t> {
    type Child<'s>
        = Commanding<'s, 't>
    where
        Self: 's;

    fn agents(&self) -> &Agents {
        self.0.agents()
    }

    fn child(&self, seat: Seat) -> Commanding<'_, 't> {
        Commanding {
            chat: self.0.child(seat),
            ended: Some(RuntimeEvent::Process("cargo test exited with 0".to_owned())),
        }
    }
}

impl Conversation for Commanding<'_, '_> {
    type Failure = Failure;
    type Model = Script;
    type Observer = Unobserved;

    fn transcript(&mut self) -> &mut Transcript {
        self.chat.transcript()
    }

    fn take_input(&mut self) -> impl Future<Output = Vec<Input>> + Send {
        self.chat.take_input()
    }

    fn model(&self) -> &Script {
        self.chat.model()
    }

    fn observer(&self) -> &Unobserved {
        self.chat.observer()
    }

    fn offered(&self) -> Vec<ToolSpec<'_>> {
        self.chat.offered()
    }

    fn request<'a>(&'a self, window: &'a Window, tools: &'a [ToolSpec<'a>]) -> Request<'a> {
        self.chat.request(window, tools)
    }

    fn dispatch<'a>(&'a self, call: &'a Call, call_ref: &'a CallRef) -> ToolFuture<'a> {
        self.chat.dispatch(call, call_ref)
    }

    fn stop(&self) -> &CancellationToken {
        self.chat.stop()
    }

    fn silent(&self, cut: bool) -> Failure {
        self.chat.silent(cut)
    }

    fn has_active_background_work(&self) -> bool {
        self.ended.is_some()
    }

    fn next_runtime_event(&mut self) -> impl Future<Output = Option<RuntimeEvent>> + Send {
        ready(self.ended.take())
    }
}

#[tokio::test]
async fn a_child_answers_after_its_own_background_command_ended() {
    let (agents, requests) = Agents::new(CAPS);
    let tools = seven(&agents);
    let script = Script::default()
        .plays(
            ROOT,
            [
                call(
                    SPAWN_AGENT,
                    json!({"message": "run the tests", "fork_turns": "none"}),
                ),
                call(WAIT_AGENT, json!({"target": 1})),
                Play::Say("done"),
            ],
        )
        .plays(
            agent(1),
            [Play::Say("waiting for them"), Play::Say("the tests passed")],
        );
    let patient = Patient(Family {
        agents: agents.clone(),
        script,
        tools: &tools,
    });
    let mut root = patient.0.root(vec![user("test it")]);
    let mut children = Children::new(requests);
    let mut state = DriveState::default();

    let ending = children
        .beside(&patient, drive(&mut root, &mut Plain, &mut state))
        .await;
    let _quiet = children.end_all(&agents);

    assert_eq!(answered(&ending), Some("done"));
    let read = results(root.transcript.messages());
    assert!(
        read.last()
            .is_some_and(|waited| waited.contains("the tests passed")),
        "{read:?}"
    );
}
