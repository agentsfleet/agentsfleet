//! A child forks only the completed turns preceding its spawn.

use std::future::ready;

use guffbolt_ai::ToolSpec;
use serde_json::{Value, json};

use super::drive;
use super::fixture::{Lent, Scripted, answered};
use super::script::{answer, calling, naming};
use crate::agents::{Action, Agents, Caps, Children, Fork, Order, SPAWN_AGENT, Spawn};
use crate::tool::{Describe, Tool, ToolFuture, ToolOutput};
use crate::{DriveState, Plain};

#[derive(Debug)]
struct ForkTool {
    agents: Agents,
    parameters: Value,
}

impl Describe for ForkTool {
    fn spec(&self) -> ToolSpec<'_> {
        ToolSpec {
            name: SPAWN_AGENT,
            description: "Forks the previous conversation.",
            parameters: &self.parameters,
        }
    }
}

impl<'c> Tool<Lent<'c>> for ForkTool {
    fn call<'a>(&'a self, _arguments: &'a Value, _cx: Lent<'c>) -> ToolFuture<'a>
    where
        Lent<'c>: 'a,
    {
        let spawn = Spawn {
            message: "check the previous work".to_owned(),
            tools: None,
            fork: Fork::All,
        };
        Box::pin(ready(ToolOutput::ordering(Order::new(
            self.agents.clone(),
            Action::Spawn(spawn),
        ))))
    }
}

#[tokio::test]
#[expect(
    clippy::expect_used,
    reason = "a queued child must retain the history supplied when it was started"
)]
async fn spawning_a_child_forks_the_completed_turns_without_the_current_call() {
    let (agents, requests) = Agents::new(Caps { open: 1, depth: 1 });
    let mut run = Scripted::new([
        calling(1),
        naming([(SPAWN_AGENT, Value::Null)]),
        answer("Queued."),
    ])
    .offering(Box::new(ForkTool {
        agents: agents.clone(),
        parameters: json!({ "type": "object" }),
    }));
    let mut children = Children::new(requests);

    let ending = drive(&mut run, &mut Plain, &mut DriveState::default()).await;

    assert_eq!(answered(&ending), Some("Queued."));
    let pause = children.end_all(&agents).expect("the child set is quiet");
    let census = agents.census(&pause).expect("snapshot while paused");
    let child = census.children.first().expect("a child was queued");
    assert_eq!(
        child.transcript,
        [
            super::script::user("deploy the fix"),
            super::script::called(1, 1),
            super::script::result("call-1-0")
        ]
    );
}
