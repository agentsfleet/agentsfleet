//! Standalone `Agents` census persistence across serialize and restore.

use guffbolt::{Ending, Extension};

use crate::family::Chat;
use crate::script::Failure;

use super::*;

struct SaveAtStep<'a> {
    agents: &'a Agents,
    at: u64,
    saved: Option<DriveState>,
}

impl<'f, 't> Extension<Chat<'f, 't>> for SaveAtStep<'_> {
    async fn before_model(
        &mut self,
        _root: &mut Chat<'f, 't>,
        number: u64,
        state: &DriveState,
    ) -> Option<Ending<Failure>> {
        if number != self.at {
            return None;
        }
        let pause = self.agents.pause().await?;
        let mut saved = state.clone();
        if self.agents.save(&pause, &mut saved) {
            self.saved = Some(saved);
        }
        None
    }
}

#[tokio::test]
async fn test_guffbolt_census_preserves_child_inbox() {
    let (agents, requests) = Agents::new(CAPS);
    let tools = seven(&agents);
    let script = Script::default()
        .plays(
            ROOT,
            [
                call(
                    SPAWN_AGENT,
                    json!({"message": "initial task", "fork_turns": "none"}),
                ),
                call(WAIT_AGENT, json!({"target": 1})),
                call(
                    SEND_INPUT,
                    json!({"target": 1, "message": "unread steering one"}),
                ),
                call(
                    SEND_INPUT,
                    json!({"target": 1, "message": "unread steering two"}),
                ),
                Play::Say("saved with unread inbox"),
            ],
        )
        .plays(agent(1), [Play::Say("initial done")]);
    let family = Family {
        agents: agents.clone(),
        script,
        tools: &tools,
    };
    let mut saving = SaveAtStep {
        agents: &family.agents,
        at: 5,
        saved: None,
    };

    let (ending, _transcript) = family
        .run(
            requests,
            vec![user("start")],
            &mut saving,
            &mut DriveState::default(),
        )
        .await;
    assert_eq!(answered(&ending), Some("saved with unread inbox"));

    let saved = saving
        .saved
        .expect("idle child set grants pause and saves census at step 5");

    // Round-trip through JSON to verify serde preserves `Counted::inbox`.
    let serialized = serde_json::to_string(&saved).expect("DriveState serializes");
    let round_tripped: DriveState =
        serde_json::from_str(&serialized).expect("DriveState deserializes");
    let first_child = round_tripped
        .children()
        .children
        .first()
        .expect("saved child 1");
    assert_eq!(
        first_child.inbox,
        vec![
            "unread steering one".to_owned(),
            "unread steering two".to_owned(),
        ],
        "unread Child.inbox entries must survive Census serialize/restore verbatim"
    );

    // Restore `Agents` from the deserialized state and verify the child receives
    // every restored unread message ahead of its follow-up prompt.
    let (restored_agents, restored_requests) = Agents::restored(CAPS, &round_tripped);
    let restored_tools = seven(&restored_agents);
    let resumed_script = Script::default()
        .plays(
            ROOT,
            [
                call(FOLLOWUP_TASK, json!({"target": 1, "message": "resume now"})),
                call(WAIT_AGENT, json!({"target": 1})),
                Play::Say("resumed cleanly"),
            ],
        )
        .plays(agent(1), [Play::Say("saw all unread messages")]);
    let resumed_family = Family {
        agents: restored_agents.clone(),
        script: resumed_script,
        tools: &restored_tools,
    };

    let (resumed_ending, _resumed_transcript) = resumed_family
        .run(
            restored_requests,
            vec![user("continue")],
            &mut Plain,
            &mut DriveState::default(),
        )
        .await;
    assert_eq!(answered(&resumed_ending), Some("resumed cleanly"));

    let child_turns = resumed_family.script.sent_by(&agent(1));
    let sent_messages = child_turns
        .first()
        .expect("child 1 ran a resumed turn")
        .messages
        .clone();
    assert_eq!(
        sent_messages,
        vec![
            user("[Source: harness]\ninitial task"),
            said("initial done"),
            user("unread steering one\n\nunread steering two\n\nresume now"),
        ],
        "restored child must read all persisted unread inbox messages before follow-up input"
    );
}
