//! A fleet's steer to a busy fleet waits for its own run, and a
//! chain of fleets steering each other has no limit.
//!
//! Named `test_integration_*` like the rest of the live-service suite; run by
//! `make test-integration`.
#![expect(
    clippy::expect_used,
    clippy::indexing_slicing,
    reason = "test target: an unmet precondition should fail the test loudly, and a step \
              indexes the JSON it was answered"
)]

use std::collections::{BTreeMap, BTreeSet};

use af_core::id::Uuid7;
use af_wire::turn::{TurnKind, sender_line};
use afd_turns::Turns;
use afd_turns::view::{Steer, Steered, steer_actor};
use agentsfleetd::supervisor::Supervisor;
use serde_json::Value;

use crate::assignments::{Assigned, assigned, next_assignment, settle, steered};
use crate::e2e::Scenario;
use crate::e2e_seed::FLEET_NAME;
use crate::steers::{Crew, TurnRow};

/// The inputs a fold answer assigned, wherever the answer nests them: each
/// input's event id and its place in the fleet's order.
fn folded(answer: &Value) -> Vec<(String, i64)> {
    let inputs = answer
        .get("inputs")
        .or_else(|| answer.pointer("/response/inputs"))
        .and_then(Value::as_array)
        .expect("a fold answer lists its inputs");
    inputs
        .iter()
        .map(|input| {
            let event = input["turn_id"]
                .as_str()
                .expect("an input names its event")
                .to_owned();
            let sequence = input["sequence"]
                .as_i64()
                .expect("an input carries its sequence");
            (event, sequence)
        })
        .collect()
}

/// A person's message to `target`, admitted into the conversation the busy
/// run is in.
async fn person_message(scene: &Scenario, target: &Uuid7) -> Steered {
    let turns = Turns::for_tests(scene.booted.database.clone(), scene.booted.bus.clone());
    Steer::new(turns)
        .append(
            target,
            &scene.workspace,
            &steer_actor("user_fixture_person"),
            r#"{"message":"also this"}"#,
            None,
        )
        .await
        .expect("the person's message is admitted")
}

/// What the live run's fold assigns: each message's event and its sequence.
async fn folded_by(scene: &Scenario, live: &Assigned) -> (Value, Vec<(String, i64)>) {
    let run = Uuid7::parse(&live.run_id).expect("a run id");
    let answer = scene
        .native_session()
        .await
        .folds(&run, live.fence, 0)
        .await
        .expect("the fold read");
    let assigned = folded(&answer);
    (answer, assigned)
}

/// On a target whose run is live, a person's message in the
/// same conversation is folded into that run, and a fleet's steer is not: it
/// is held as its own event once the run reports.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fleet_steer_runs_as_its_own_run_on_a_busy_target() {
    let mut supervisor = Supervisor::new();
    let crew = Crew::boot(&mut supervisor).await;
    let target = crew.running_sibling("busy-target").await;
    let (sender_run, sender_fence) = crew.speaking.run_seeded().await;
    crew.workers(2).await;
    let scene = crew.run();
    let busy =
        crate::e2e_event::enqueue(&scene.booted, &target, &scene.workspace, TurnKind::Chat).await;
    let live = assigned(scene, &busy).await;

    let person = person_message(scene, &target).await;
    let (status, answer) = crew
        .steer((&sender_run, sender_fence), &target, "and this")
        .await;
    assert_eq!(status, 202, "{answer}");
    let fleet_event = steered(&answer);

    let (answer, folded_in) = folded_by(scene, &live).await;
    let (_, read_through) = folded_in
        .iter()
        .find(|(event, _)| event == &person.turn_id)
        .expect("the person's message is folded into the live scene");
    let stolen = folded_in
        .iter()
        .any(|(event, _)| event == fleet_event.as_str());
    assert!(!stolen, "{answer}");

    // The run reports the last folded message it read, as a runner does, so
    // the person's message settles with it and only the steer is left.
    let mut report = crate::wire::report_body(&live.run_id, &live.turn_id, live.fence);
    report["folded_through_sequence"] = serde_json::json!(read_through);
    let reported = crate::wire::report(scene, &report).await;
    assert!(reported.is_ok(), "the live scene settles: {reported:?}");
    let own = assigned(scene, &fleet_event).await;
    settle(scene, &own).await;
    crew.finish(supervisor).await;
}

/// Who steers whom in the chain, and what each fleet is called.
struct Ring {
    names: BTreeMap<String, &'static str>,
    sends: BTreeMap<String, Vec<Uuid7>>,
}

/// A steers B; B steers C and answers A; C steers D; D steers A.
async fn ring(crew: &Crew) -> (Uuid7, Ring) {
    let a = crew.run().fleet.clone();
    let b = crew.running_sibling("chain-b").await;
    let c = crew.running_sibling("chain-c").await;
    let d = crew.running_sibling("chain-d").await;
    let names = BTreeMap::from([
        (a.to_string(), FLEET_NAME),
        (b.to_string(), "chain-b"),
        (c.to_string(), "chain-c"),
        (d.to_string(), "chain-d"),
    ]);
    let sends = BTreeMap::from([
        (a.to_string(), vec![b.clone()]),
        (b.to_string(), vec![c.clone(), a.clone()]),
        (c.to_string(), vec![d.clone()]),
        (d.to_string(), vec![a.clone()]),
    ]);
    (a, Ring { names, sends })
}

/// Sends "pass it on" to each of `targets` from the run `(run, fence)` of
/// `sender`, noting for each admitted event the line its message must lead with.
async fn pass_it_on(
    crew: &Crew,
    scene: (&str, u64),
    sender: (&Uuid7, &str),
    targets: &[Uuid7],
    expected: &mut BTreeMap<String, String>,
) {
    for target in targets {
        let (status, answer) = crew.steer(scene, target, "pass it on").await;
        assert_eq!(status, 202, "{answer}");
        expected.insert(
            steered(&answer).to_string(),
            sender_line(sender.1, sender.0.as_str()),
        );
    }
}

/// A steers B; B steers C and answers A; C steers D; D steers
/// A. Every steer is admitted, and each event reads the line naming its
/// sender.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fleet_steer_chain_has_no_limit_and_the_receiver_answers() {
    let mut supervisor = Supervisor::new();
    let crew = Crew::boot(&mut supervisor).await;
    let (a, ring) = ring(&crew).await;
    let (run, fence) = crew.speaking.run_seeded().await;
    let mut expected: BTreeMap<String, String> = BTreeMap::new();
    let starts = &ring.sends[&a.to_string()];
    pass_it_on(
        &crew,
        (&run, fence),
        (&a, FLEET_NAME),
        starts,
        &mut expected,
    )
    .await;
    let seeded = crate::wire::report_body(&run, &crew.run().turn_id, fence);
    assert!(
        crate::wire::report(crew.run(), &seeded).await.is_ok(),
        "the seeded scene settles"
    );

    let mut ran = BTreeSet::from([a.to_string()]);
    while !expected.is_empty() {
        let assignment = next_assignment(crew.run()).await;
        let line = expected
            .remove(&assignment.turn_id.to_string())
            .expect("only a steer this chain sent is assigned");
        assert!(
            assignment.message.starts_with(&format!("{line}\n")),
            "{}",
            assignment.message
        );
        let receiver = assignment.fleet_id.to_string();
        if ran.insert(receiver.clone()) {
            let sender = (&assignment.fleet_id, ring.names[&receiver]);
            let sends = &ring.sends[&receiver];
            pass_it_on(
                &crew,
                (&assignment.run_id, assignment.fence),
                sender,
                sends,
                &mut expected,
            )
            .await;
        }
        settle(crew.run(), &assignment).await;
    }
    assert_eq!(ran.len(), 4, "every fleet ran: {ran:?}");
    crew.finish(supervisor).await;
}

async fn assert_receipt_only(crew: &Crew, sender: (&str, u64), target: &Uuid7) {
    for intent in ["unknown", "acknowledgment"] {
        let (status, receipt) = crew.steer_as(sender, target, intent, "received").await;
        if intent == "unknown" {
            assert_eq!(status, 400, "{receipt}");
        } else {
            assert_eq!(status, 202, "{receipt}");
            assert_eq!(receipt, serde_json::json!({"disposition":"acknowledged"}));
        }
    }
    assert_eq!(crew.turns(target).await, Vec::<TurnRow>::new());
}

/// A receipt cannot enqueue work. A pair that repeats under new intent
/// labels stops, but a new result on that same run can still wake the peer.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fleet_steer_suppresses_receipts_and_only_the_unchanged_pair() {
    let mut supervisor = Supervisor::new();
    let crew = Crew::boot(&mut supervisor).await;
    let a = &crew.run().fleet;
    let b = crew.running_sibling("partner").await;
    let c = crew.running_sibling("third").await;
    let (run, fence) = crew.speaking.run_seeded().await;
    let sender = (run.as_str(), fence);
    assert_receipt_only(&crew, sender, &b).await;
    let (status, start) = crew.steer_as(sender, &b, "question", "ready?").await;
    assert_eq!(status, 202, "{start}");
    let report = crate::wire::report_body(&run, &crew.run().turn_id, fence);
    crate::wire::report(crew.run(), &report)
        .await
        .expect("the sender settles before the first reply");
    let mut live = assigned(crew.run(), &steered(&start)).await;
    for (target, intent, text) in [(a, "result", "yes"), (&b, "request", "ready?")] {
        let (status, work) = crew
            .steer_as((&live.run_id, live.fence), target, intent, text)
            .await;
        assert_eq!(status, 202, "{work}");
        assert_eq!(work["disposition"], "admitted");
        settle(crew.run(), &live).await;
        live = assigned(crew.run(), &steered(&work)).await;
    }
    let count = crew.turns(a).await.len();
    let held = (live.run_id.as_str(), live.fence);
    let (status, receipt) = crew.steer_as(held, a, "blocker", "yes").await;
    assert_eq!(status, 202, "{receipt}");
    assert_eq!(receipt, serde_json::json!({"disposition":"unchanged"}));
    assert_eq!(crew.turns(a).await.len(), count);

    let (_, third) = crew.steer_as(held, &c, "result", "yes").await;
    assert_eq!(third["disposition"], "admitted");
    let (_, changed) = crew
        .steer_as(held, a, "blocker", "new conflict in file B")
        .await;
    assert_eq!(changed["disposition"], "admitted");
    assert_eq!(crew.turns(a).await.len(), count + 1);
    settle(crew.run(), &live).await;
    for _ in 0..2 {
        let next = next_assignment(crew.run()).await;
        if next.fleet_id == *a {
            let (_, answer) = crew
                .steer_as((&next.run_id, next.fence), &b, "question", "ready?")
                .await;
            assert_eq!(answer["disposition"], "admitted");
        }
        settle(crew.run(), &next).await;
    }
    let last = next_assignment(crew.run()).await;
    settle(crew.run(), &last).await;
    crew.finish(supervisor).await;
}
