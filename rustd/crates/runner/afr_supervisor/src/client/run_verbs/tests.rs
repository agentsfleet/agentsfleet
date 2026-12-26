//! The schedules and messages verbs on the wire: method, path, fence.

#![expect(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "test target: a fixture that cannot be built is a broken test, and a step \
              indexes the calls it just sent"
)]

use af_core::id::Uuid7;
use afr_tools::ScheduleCall;

use crate::client::{Method, Verb};
use crate::test_support::{FENCING, RUN_ID, drain, json, plane};

/// A cursor a page named, and the query it goes on with, escaped.
const CURSOR: &str = "2027-01-01T00:00:00Z:row";
const AFTER: &str = "starting_after=2027-01-01T00%3A00%3A00Z%3Arow";

/// A timer id, as `schedule(action: "list")` names one.
const TIMER: &str = "01890a5d-ac96-774b-bcce-b302099a80aa";

/// What one call put on the wire: verb, method, path, and body as JSON.
type Sent = (Verb, Method, String, Option<serde_json::Value>);

/// Sends every timers call and the message, and answers what went out.
async fn sent() -> Vec<Sent> {
    let (plane, mut calls) = plane(|_call| json(&serde_json::json!({"delivered": true})));
    let run = Uuid7::parse(RUN_ID).unwrap();
    let timer = Uuid7::parse(TIMER).unwrap();
    let timer_calls = [
        ScheduleCall::Create {
            call_number: 1,
            prompt: "weekly check",
            duration_seconds: None,
            timer_condition: None,
            cancel_sender_id: None,
            cron_expression: Some("0 9 * * 1"),
            timezone: Some("Asia/Kolkata"),
            exact_timing: true,
            max_iterations: Some(3),
            daemon: true,
        },
        ScheduleCall::List {
            starting_after: None,
        },
        ScheduleCall::List {
            starting_after: Some(CURSOR),
        },
        ScheduleCall::Cancel { timer_id: &timer },
    ];
    for call in timer_calls {
        plane.schedules(&run, FENCING, call).await.unwrap();
    }
    plane
        .message(&run, FENCING, 4, "fix pushed", None)
        .await
        .unwrap();
    drain(&mut calls)
        .into_iter()
        .map(|call| {
            let body = call
                .body
                .as_ref()
                .map(|bytes| serde_json::from_slice(bytes).unwrap());
            (call.verb, call.verb.method(), call.path.into_owned(), body)
        })
        .collect()
}

#[tokio::test]
async fn every_run_verb_carries_its_method_path_and_fence() {
    let collection = format!("/v1/runners/me/runs/{RUN_ID}/timers");
    let member = format!("{collection}/{TIMER}");
    let fence = format!("fencing_token={FENCING}");
    let calls = sent().await;
    let routes: Vec<(Verb, Method, &str)> = calls
        .iter()
        .map(|(verb, method, path, _body)| (*verb, *method, path.as_str()))
        .collect();
    assert_eq!(
        routes,
        vec![
            (Verb::TimerCreate, Method::Post, collection.as_str()),
            (
                Verb::TimerList,
                Method::Get,
                format!("{collection}?{fence}").as_str()
            ),
            (
                Verb::TimerList,
                Method::Get,
                format!("{collection}?{fence}&{AFTER}").as_str()
            ),
            (
                Verb::TimerCancel,
                Method::Delete,
                format!("{member}?{fence}").as_str()
            ),
            (
                Verb::Message,
                Method::Post,
                format!("/v1/runners/me/runs/{RUN_ID}/messages").as_str()
            ),
        ]
    );
}

/// Every body carries the run's fence and the fields its call named, and no
/// read or delete has a body at all.
#[tokio::test]
async fn every_run_verb_body_carries_its_fence_and_fields() {
    let calls = sent().await;
    for (verb, method, _path, body) in &calls {
        match method {
            Method::Get | Method::Delete => assert!(body.is_none(), "{verb:?}"),
            Method::Post | Method::Patch | Method::Put => {
                let token = body
                    .as_ref()
                    .and_then(|body| body["fencing_token"].as_u64());
                assert_eq!(token, Some(FENCING), "{verb:?}");
            }
        }
    }
    let create = calls[0].3.as_ref().unwrap();
    assert_eq!(create["prompt"], "weekly check");
    assert_eq!(create["cron_expression"], "0 9 * * 1");
    assert_eq!(create["timezone"], "Asia/Kolkata");
    assert_eq!(create["exact_timing"], true);
    assert_eq!(create["max_iterations"], 3);
    assert_eq!(create["daemon"], true);
    assert_eq!(calls[4].3.as_ref().unwrap()["text"], "fix pushed");
}

/// A create, an edit, a run-now and a message each name their call's item:
/// a minted id and the call's number in its run.
#[tokio::test]
async fn every_effect_body_names_its_item() {
    let calls = sent().await;
    for (index, call_number) in [(0, 1), (4, 4)] {
        let body = calls[index].3.as_ref().unwrap();
        assert_eq!(body["call_number"], call_number, "{:?}", calls[index].0);
        let item_id = body["item_id"].as_str().unwrap();
        assert!(Uuid7::parse(item_id).is_ok(), "{item_id}");
    }
    assert!(calls[4].3.as_ref().unwrap().get("channel").is_none());
}

/// A retried message reuses its item id and channel across transient failures.
#[tokio::test(start_paused = true)]
async fn a_retried_message_names_the_same_item() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let attempts = AtomicUsize::new(0);
    let (plane, mut calls) = plane(move |call| match attempts.fetch_add(1, Ordering::SeqCst) {
        0 => crate::test_support::Answer::Fail(crate::error::unavailable(call.verb, 503)),
        _ => json(&serde_json::json!({"delivered": true})),
    });
    let run = Uuid7::parse(RUN_ID).unwrap();
    plane
        .message(&run, FENCING, 7, "fix pushed", Some("#ops"))
        .await
        .unwrap();
    let bodies: Vec<serde_json::Value> = drain(&mut calls)
        .iter()
        .map(|call| serde_json::from_slice(call.body.as_ref().unwrap()).unwrap())
        .collect();
    assert_eq!(bodies.len(), 2, "one blip, one retry");
    assert_eq!(bodies[0]["item_id"], bodies[1]["item_id"]);
    assert_eq!(
        [&bodies[0]["channel"], &bodies[1]["channel"]],
        ["#ops", "#ops"]
    );
}

/// Each method reaches the HTTP client as the method it names; a PATCH sent
/// as a POST would be refused by the route, and a DELETE as a GET would read.
#[test]
fn every_method_is_sent_as_itself() {
    let cases = [
        (Method::Get, reqwest::Method::GET),
        (Method::Post, reqwest::Method::POST),
        (Method::Put, reqwest::Method::PUT),
        (Method::Patch, reqwest::Method::PATCH),
        (Method::Delete, reqwest::Method::DELETE),
    ];
    for (method, http) in cases {
        assert_eq!(method.http(), http, "{method:?}");
    }
}

/// The fleets reads carry the fence and the page in their query, and the
/// steer posts its fenced body to the run's steers path.
#[tokio::test]
async fn the_fleet_verbs_reach_their_paths_with_the_fence() {
    let (plane, mut calls) = plane(|_call| json(&serde_json::json!({})));
    let run = Uuid7::parse(RUN_ID).unwrap();
    let fleet = Uuid7::parse(TIMER).unwrap();
    let list = afr_tools::FleetsCall::List {
        limit: Some(3),
        starting_after: None,
    };
    let events = afr_tools::FleetsCall::Events {
        fleet: &fleet,
        limit: None,
        starting_after: Some("c 1"),
    };
    plane.fleets(&run, FENCING, list).await.unwrap();
    plane.fleets(&run, FENCING, events).await.unwrap();
    plane
        .fleet_steer(&run, FENCING, &fleet, "run the check")
        .await
        .unwrap();
    let sent = drain(&mut calls);
    let root = format!("/v1/runners/me/runs/{RUN_ID}");
    let fence = format!("fencing_token={FENCING}");
    assert_eq!(sent[0].verb, Verb::FleetList);
    assert_eq!(sent[0].path, format!("{root}/fleets?{fence}&limit=3"));
    assert_eq!(sent[1].verb, Verb::FleetTurns);
    assert_eq!(
        sent[1].path,
        format!("{root}/fleets/{TIMER}/turns?{fence}&starting_after=c+1")
    );
    assert_eq!(sent[2].verb, Verb::FleetSteer);
    assert_eq!(sent[2].path, format!("{root}/steers"));
    let body: serde_json::Value = serde_json::from_slice(sent[2].body.as_ref().unwrap()).unwrap();
    assert_eq!(body["fencing_token"].as_u64(), Some(FENCING));
    assert_eq!(body["fleet_id"], TIMER);
    assert_eq!(body["text"], "run the check");
}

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

#[tokio::test(start_paused = true)]
async fn notify_verb_sends_fence_retries_503_and_bridges_run_verbs() {
    use af_wire::notify::NotifyPriority;
    use afr_tools::RunVerbs as _;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let attempts = AtomicUsize::new(0);
    let (plane, mut calls) = plane(move |call| {
        assert_eq!(call.verb, Verb::Notify);
        if attempts.fetch_add(1, Ordering::SeqCst) == 0 {
            crate::test_support::Answer::Fail(crate::error::unavailable(call.verb, 503))
        } else {
            json(&serde_json::json!({"delivered": true}))
        }
    });
    let run = Uuid7::parse(RUN_ID).unwrap();
    let reply = plane
        .notify(
            &run,
            FENCING,
            3,
            "deploy done",
            Some("ops"),
            NotifyPriority::High,
        )
        .await
        .unwrap();
    assert!(reply.delivered);
    let sent = drain(&mut calls);
    assert_eq!(sent.len(), 2, "one 503 blip, one retry");
    let first: serde_json::Value = serde_json::from_slice(sent[0].body.as_ref().unwrap()).unwrap();
    let second: serde_json::Value = serde_json::from_slice(sent[1].body.as_ref().unwrap()).unwrap();
    assert_eq!(first["item_id"], second["item_id"]);
    assert_eq!(first["fencing_token"], FENCING);
    assert_eq!(first["title"], "ops");
    assert_eq!(first["priority"], "high");

    let stop = tokio_util::sync::CancellationToken::new();
    let halt = crate::halt::Halt::new(stop.clone());
    let decisions = crate::verbs::PendingDecisions::default();
    let verbs = crate::verbs::FencedVerbs::new(&plane, &run, FENCING, &halt, &stop, &decisions);
    assert!(
        verbs
            .notify(4, "second alert", None, NotifyPriority::Normal)
            .await
            .unwrap()
    );
}
