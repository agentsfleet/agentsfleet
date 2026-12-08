#![expect(
    clippy::unwrap_used,
    reason = "test module: a scripted spawn with a script left cannot fail"
)]

use std::time::Duration;

use af_core::test_util::trace::Capture;
use guffbolt::tools::env::{Env as _, ProcessId, Spawn};

use super::{
    EVENT_COMPLETED, EVENT_KILL_REFUSED, EVENT_STARTED, SESSIONS_PER_RUN_MAX, SESSIONS_PROTECTED,
    Sessions,
};
use crate::SandboxEnv;
use crate::sandbox::{ScriptedGuest, ScriptedProcess};

const SHELL: &str = "/bin/sh";
const STARTS_LEFT: usize = 2;

fn env(agent: &ScriptedGuest) -> SandboxEnv<'_> {
    SandboxEnv::new(agent)
}

fn kills(agent: &ScriptedGuest) -> Vec<ProcessId> {
    agent
        .killed()
        .into_iter()
        .map(|id| ProcessId::new(id.get()))
        .collect()
}

fn exit(agent: &ScriptedGuest, id: ProcessId, code: i32) -> bool {
    agent.end(
        afr_guest_client::ProcessId::new(id.get()),
        af_guest_wire::Ending::Exited(code),
    )
}

async fn opened(agent: &ScriptedGuest, sessions: &Sessions, daemon: bool) -> ProcessId {
    let slot = sessions.make_room(&env(agent)).await;
    let process = env(agent).spawn(&Spawn::program(SHELL)).await.unwrap();
    let id = process.id;
    sessions.register_starting(slot, id, SHELL, daemon, env(agent).edge_bytes());
    sessions.promote_background(id, process, b"", None);
    id
}

fn endings(capture: &Capture) -> Vec<String> {
    capture
        .events()
        .iter()
        .filter(|event| event.field("event") == Some(EVENT_COMPLETED))
        .filter_map(|event| event.field("ending").map(str::to_owned))
        .collect()
}

#[tokio::test]
async fn should_kill_every_running_session_and_skip_an_ended_one() {
    let capture = Capture::install();
    let agent = ScriptedGuest::new([
        ScriptedProcess::stays_open(""),
        ScriptedProcess::stays_open(""),
        ScriptedProcess::stays_open(""),
    ]);
    let sessions = Sessions::default();
    let running = opened(&agent, &sessions, false).await;
    let also_running = opened(&agent, &sessions, false).await;
    let exited = opened(&agent, &sessions, false).await;
    assert!(exit(&agent, exited, 0));
    let _ = tokio::time::timeout(Duration::from_secs(1), sessions.next_event())
        .await
        .unwrap();

    let killed = sessions.close_all(&env(&agent)).await;

    assert_eq!(killed, 2);
    assert_eq!(kills(&agent), [running, also_running]);
    assert!(sessions.is_quiescent());
    assert_eq!(endings(&capture), ["exited", "interrupted", "interrupted"]);
}

#[tokio::test]
async fn should_forget_a_session_whose_kill_is_refused() {
    let capture = Capture::install();
    let agent = ScriptedGuest::new([ScriptedProcess::stays_open("")]);
    let sessions = Sessions::default();
    let id = opened(&agent, &sessions, false).await;
    assert!(agent.forget(afr_guest_client::ProcessId::new(id.get())));

    let killed = sessions.close_all(&env(&agent)).await;

    assert_eq!(killed, 1);
    assert_eq!(sessions.is_running(id), Some(false));
    let refused = capture.only(EVENT_KILL_REFUSED);
    assert_eq!(refused.field("session_id"), Some("1"));
}

#[tokio::test]
async fn should_not_kill_a_session_whose_agent_is_gone() {
    let agent = ScriptedGuest::new([ScriptedProcess::vanishes("")]);
    let sessions = Sessions::default();
    opened(&agent, &sessions, false).await;
    let _ = tokio::time::timeout(Duration::from_secs(1), sessions.next_event())
        .await
        .unwrap();

    let killed = sessions.close_all(&env(&agent)).await;

    assert_eq!(killed, 0);
    assert_eq!(kills(&agent), []);
}

#[tokio::test]
async fn should_log_session_start_and_completion() {
    let capture = Capture::install();
    let agent = ScriptedGuest::new([ScriptedProcess::stays_open("")]);
    let sessions = Sessions::default();
    let id = opened(&agent, &sessions, false).await;
    assert!(exit(&agent, id, 3));
    let _ = tokio::time::timeout(Duration::from_secs(1), sessions.next_event())
        .await
        .unwrap();

    assert_eq!(sessions.is_running(id), Some(false));
    assert_eq!(capture.only(EVENT_STARTED).field("session_id"), Some("1"));
    assert_eq!(endings(&capture), ["exited"]);
}

async fn full(count: usize) -> (ScriptedGuest, Sessions, Vec<ProcessId>) {
    let agent =
        ScriptedGuest::new((0..count + STARTS_LEFT).map(|_| ScriptedProcess::stays_open("")));
    let sessions = Sessions::default();
    let mut ids = Vec::new();
    for _ in 0..count {
        ids.push(opened(&agent, &sessions, false).await);
    }
    (agent, sessions, ids)
}

#[tokio::test]
async fn should_make_room_by_killing_the_least_recently_used_session() {
    let capture = Capture::install();
    let (agent, sessions, ids) = full(SESSIONS_PER_RUN_MAX).await;
    let first = ids.first().copied().ok_or("missing first").unwrap();
    let second = ids.get(1).copied().ok_or("missing second").unwrap();
    let _ = sessions.status(first, 64).unwrap();

    let _slot = sessions.make_room(&env(&agent)).await;

    assert_eq!(kills(&agent), [second]);
    assert_eq!(sessions.is_running(first), Some(true));
    assert_eq!(endings(&capture), ["interrupted"]);
}

#[tokio::test]
async fn should_protect_most_recently_used_sessions() {
    let (agent, sessions, ids) = full(SESSIONS_PER_RUN_MAX).await;
    let recent = ids
        .get(SESSIONS_PER_RUN_MAX - SESSIONS_PROTECTED)
        .copied()
        .ok_or("missing protected session")
        .unwrap();

    let _slot = sessions.make_room(&env(&agent)).await;

    assert_eq!(sessions.is_running(recent), Some(true));
    assert_eq!(kills(&agent), [*ids.first().unwrap()]);
}

#[tokio::test]
async fn recovery_boundary_refuses_ephemeral_and_reserved_but_admits_daemons() {
    let agent = ScriptedGuest::new([
        ScriptedProcess::stays_open(""),
        ScriptedProcess::stays_open(""),
    ]);
    let sessions = Sessions::default();
    assert!(sessions.is_quiescent());

    let reserved = sessions.make_room(&env(&agent)).await;
    assert!(!sessions.is_quiescent());
    drop(reserved);
    assert!(sessions.is_quiescent());

    let daemon_id = opened(&agent, &sessions, true).await;
    assert!(
        sessions.is_quiescent(),
        "daemon processes allow boundary checkpoints"
    );
    let daemons = sessions.running_daemons();
    assert_eq!(daemons.len(), 1);
    assert_eq!(daemons.first().unwrap().process_id, daemon_id.get());

    let _ephemeral_id = opened(&agent, &sessions, false).await;
    assert!(!sessions.is_quiescent(), "ephemeral process blocks capture");

    sessions.close_all(&env(&agent)).await;
    assert!(sessions.is_quiescent());
}
