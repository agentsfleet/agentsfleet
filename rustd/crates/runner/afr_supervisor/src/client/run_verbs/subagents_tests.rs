//! The subagent verbs on the wire: method, path, fence.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test target: a fixture that cannot be built is a broken test, and a step \
              indexes the calls it just sent"
)]

use af_core::id::Uuid7;

use crate::client::run_verbs::tests::{AFTER, CURSOR, TIMER};
use crate::client::{Method, Verb};
use crate::test_support::{FENCING, RUN_ID, drain, json, plane};

#[tokio::test]
async fn every_subagent_verb_carries_its_method_path_and_fence() {
    let (plane, mut calls) = plane(|_call| json(&serde_json::json!({})));
    let run = Uuid7::parse(RUN_ID).unwrap();
    let child = Uuid7::parse(TIMER).unwrap();
    let verbs = [
        afr_tools::SubagentCall::Define {
            call_number: 1,
            name: "researcher",
            description: "Inspects code",
            system_prompt: "Read files.",
        },
        afr_tools::SubagentCall::Invoke {
            call_number: 2,
            type_name: Some("researcher"),
            role: "Code Auditor",
            prompt: "Check tests",
            model: Some("pro"),
            workspace: af_wire::subagent_verb::WorkspaceMode::Share,
        },
        afr_tools::SubagentCall::SendMessage {
            call_number: 3,
            recipient_lane_id: &child,
            message: "focus on auth",
        },
        afr_tools::SubagentCall::List {
            starting_after: Some(CURSOR),
        },
        afr_tools::SubagentCall::Kill { child_id: &child },
        afr_tools::SubagentCall::KillAll,
    ];
    for call in verbs {
        plane.subagents(&run, FENCING, call).await.unwrap();
    }
    let sent = drain(&mut calls);
    let root = format!("/v1/runners/me/runs/{RUN_ID}");
    let fence = format!("fencing_token={FENCING}");
    let actual: Vec<(Verb, Method, &str)> = sent
        .iter()
        .map(|call| (call.verb, call.verb.method(), call.path.as_ref()))
        .collect();
    assert_eq!(
        actual,
        vec![
            (
                Verb::SubagentDefine,
                Method::Post,
                format!("{root}/subagent_roles").as_str()
            ),
            (
                Verb::SubagentInvoke,
                Method::Post,
                format!("{root}/subagents").as_str()
            ),
            (
                Verb::SubagentMessage,
                Method::Post,
                format!("{root}/subagents/messages").as_str()
            ),
            (
                Verb::SubagentList,
                Method::Get,
                format!("{root}/subagents?{fence}&{AFTER}").as_str()
            ),
            (
                Verb::SubagentKill,
                Method::Delete,
                format!("{root}/subagents/{TIMER}?{fence}").as_str()
            ),
            (
                Verb::SubagentKillAll,
                Method::Delete,
                format!("{root}/subagents?{fence}").as_str()
            ),
        ]
    );
    let define: serde_json::Value = serde_json::from_slice(sent[0].body.as_ref().unwrap()).unwrap();
    assert_eq!(define["name"], "researcher");
    assert_eq!(define["fencing_token"], FENCING);
    let msg: serde_json::Value = serde_json::from_slice(sent[2].body.as_ref().unwrap()).unwrap();
    assert_eq!(msg["recipient_lane_id"], TIMER);
    assert_eq!(msg["message"], "focus on auth");
}
