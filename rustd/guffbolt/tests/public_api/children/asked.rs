//! A child that asks a question has no one to answer it, so the question never
//! holds up its next turn.

use super::*;

/// A root that interrupts its child in the step that asked, then gives it
/// another task. The child's step also waits on a grandchild that never ends.
fn asking_child() -> Script {
    let spin = json!({"message": "spin", "fork_turns": "none", "tools": ["list_agents"]});
    let asked = vec![
        ("ask_user", json!({"question": "Ship it?"})),
        (WAIT_AGENT, json!({"target": 2, "timeout_ms": 600_000})),
    ];
    Script::default()
        .plays(
            ROOT,
            [
                call(
                    SPAWN_AGENT,
                    json!({"message": "ship", "fork_turns": "none"}),
                ),
                call(WAIT_AGENT, json!({"target": 1, "timeout_ms": 0})),
                call(INTERRUPT_AGENT, json!({"target": 1})),
                call(WAIT_AGENT, json!({"target": 1})),
                call(FOLLOWUP_TASK, json!({"target": 1, "message": "go on"})),
                call(WAIT_AGENT, json!({"target": 1})),
                Play::Say("shipped"),
            ],
        )
        .plays(
            agent(1),
            [
                call(SPAWN_AGENT, spin),
                Play::Call(asked),
                Play::Say("went on"),
            ],
        )
        .plays(agent(2), [Play::Hang])
}

/// A child has no person to ask. One interrupted in the step that asked
/// takes its next task: the question reads as answered with that, once, and
/// the turn goes to the model rather than waiting on it.
#[tokio::test]
async fn a_child_interrupted_after_it_asked_takes_its_next_task() {
    let (agents, requests) = Agents::new(Caps { depth: 3, open: 3 });
    let config = ToolsConfig::new(TOOLS.into_iter().chain(["ask_user"])).expect("eight names");
    let tools = Tools::builder()
        .with_agents(&agents)
        .build(&config)
        .expect("the run's children are given");
    let family = Family {
        agents: agents.clone(),
        script: asking_child(),
        tools: &tools,
    };

    let (ending, transcript) = family
        .run(
            requests,
            vec![user("go")],
            &mut Plain,
            &mut DriveState::default(),
        )
        .await;

    assert_eq!(answered(&ending), Some("shipped"));
    assert_eq!(
        results(&transcript).last().map(String::as_str),
        Some(r#"{"status":"done","answer":"went on"}"#)
    );
    let next = family.script.sent_by(&agent(1));
    let read = next.get(2).map(|sent| results(&sent.messages));
    assert_eq!(
        read.as_ref().map(Vec::len),
        Some(3),
        "each of its three calls reads one result: {read:?}"
    );
}
