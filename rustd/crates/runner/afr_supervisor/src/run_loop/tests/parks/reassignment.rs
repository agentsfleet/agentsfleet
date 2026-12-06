//! A reassignment between two of a fleet's runs: the park the first run
//! left was built to reach what the runner was assigned then, so the next
//! run, under another egress, builds fresh and the park ends.

#![expect(
    clippy::unwrap_used,
    reason = "test module: a failed precondition should fail the test loudly"
)]

use std::net::{IpAddr, Ipv4Addr};

use af_core::test_util::trace::Capture;
use af_wire::runner::NetworkPolicy;

use super::tests::{Counted, NEXT_RUN_ID, released, releases, resumed, settled};
use crate::egress::Egress;
use crate::parks::Release;
use crate::test_support::{
    Behaviour, FLEET_ID, FakeAgent, FakeEngine, FakeResolver, RUN_ID, Rig, assigned, daemon,
    payload,
};

/// Two registries the resolver answers, at different addresses.
const MIRROR: &str = "mirror.example";
const OTHER_MIRROR: &str = "other-mirror.example";

/// A rig with room for parks, resolving both registries.
fn parking_rig() -> (Rig, Counted) {
    let engine = FakeEngine::default();
    let counted = Counted::of(&engine);
    let resolver = FakeResolver::answering(&[
        (MIRROR, &[IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1))]),
        (OTHER_MIRROR, &[IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2))]),
    ]);
    let rig = Rig::resolving(
        daemon(|_call| None),
        engine,
        FakeAgent::new(Behaviour::Answer),
        resolver,
    );
    rig.lessee.parks.resize(2);
    (rig, counted)
}

/// The fleet's next run is told to resume, but the runner's egress changed
/// since its park was built: from the host's network to none, and from one
/// allowlist to another. Each time the run builds fresh and the park ends as
/// a mismatch, never serving it.
#[tokio::test(start_paused = true)]
async fn test_reassignment_retires_parked_sandboxes() {
    let reassignments: [(Egress, Egress); 2] = [
        (
            assigned(NetworkPolicy::AllowAll, &[]),
            assigned(NetworkPolicy::DenyAllEgress, &[]),
        ),
        (
            assigned(NetworkPolicy::AllowListEgress, &[MIRROR]),
            assigned(NetworkPolicy::AllowListEgress, &[OTHER_MIRROR]),
        ),
    ];

    for (before, after) in reassignments {
        let capture = Capture::install();
        let (rig, counted) = parking_rig();

        rig.run_under(&payload(RUN_ID, FLEET_ID), &before)
            .await
            .unwrap();
        rig.run_under(&resumed(NEXT_RUN_ID, FLEET_ID), &after)
            .await
            .unwrap();
        settled(&rig).await;

        assert_eq!(
            counted.read(),
            (2, 2, 0, 2),
            "built fresh, never resumed: {before:?} then {after:?}"
        );
        assert_eq!(
            releases(&capture),
            [
                released(FLEET_ID, Release::Mismatch),
                released(FLEET_ID, Release::Shutdown)
            ]
        );
    }
}

/// The same egress at the next run keeps the park: it is resumed and serves.
#[tokio::test(start_paused = true)]
async fn an_unchanged_egress_keeps_the_park() {
    let (rig, counted) = parking_rig();
    let egress = assigned(NetworkPolicy::AllowListEgress, &[MIRROR]);

    rig.run_under(&payload(RUN_ID, FLEET_ID), &egress)
        .await
        .unwrap();
    rig.run_under(&resumed(NEXT_RUN_ID, FLEET_ID), &egress)
        .await
        .unwrap();

    assert_eq!(
        counted.read(),
        (1, 2, 1, 0),
        "one sandbox, resumed and parked"
    );
}

/// Dimension 4.7: a task run on a runner holding the fleet's parked sandbox
/// leaves that park untouched so the fleet's next chat run still reuses it;
/// a chat run on another fleet still releases it when park room is full.
#[tokio::test(start_paused = true)]
async fn a_task_run_keeps_the_fleets_parked_sandbox() {
    use super::tests::{healthy, parking_rig as park_rig, parks_nothing};
    use crate::test_support::{GRANTED_UNTIL, OUTCOME, PROCESSED, reported};
    use af_wire::durable_task::{
        DurableTaskContext, DurableTaskLimits, DurableTaskState, DurableTaskTarget,
        DurableTaskUsage,
    };

    const OTHER_FLEET: &str = "01890a5d-ac96-774b-bcce-b302099a80bb";
    const THIRD_RUN: &str = "01890a5d-ac96-774b-bcce-b302099a805f";
    const FOURTH_RUN: &str = "01890a5d-ac96-774b-bcce-b302099a8060";

    let capture = Capture::install();
    let (mut rig, counted) = park_rig(healthy, FakeEngine::default(), Behaviour::Answer);
    rig.lessee.parks.resize(2);

    rig.run(&payload(RUN_ID, FLEET_ID)).await.unwrap();
    let _chat_calls = rig.calls();
    assert_eq!(
        rig.lessee.parks.fleets().await,
        [af_core::id::Uuid7::parse(FLEET_ID).unwrap()]
    );

    let mut task_run = payload(NEXT_RUN_ID, FLEET_ID);
    task_run.durable_task = Some(DurableTaskContext {
        durable_task_id: "01890a5d-ac96-774b-bcce-b302099a8099".into(),
        title: "lint-fixer".into(),
        originating_item_id: "01890a5d-ac96-774b-bcce-b302099a8098".into(),
        target: DurableTaskTarget::ApiOnly,
        generation: 1,
        stop_generation: 0,
        objective: "fix lint".into(),
        goal_digest: "a".repeat(64).into(),
        questions: vec![],
        state: DurableTaskState::Running,
        covered_input_sequence: 0,
        input_sequence: 0,
        effect_cursor: 0,
        confirmed_effect_watermark: 0,
        checkpoint_id: None,
        checkpoint_generation: None,
        checkpoint_commit_oid: None,
        expires_at: GRANTED_UNTIL,
        limits: DurableTaskLimits::default(),
        usage: DurableTaskUsage::default(),
    });
    rig.run(&task_run).await.unwrap();
    let task_report = reported(&rig.calls());
    assert_eq!(
        task_report.get(OUTCOME).and_then(serde_json::Value::as_str),
        Some(PROCESSED),
        "{task_report}"
    );
    parks_nothing(&task_report);
    assert_eq!(
        rig.lessee.parks.fleets().await,
        [af_core::id::Uuid7::parse(FLEET_ID).unwrap()],
        "the fleet's parked chat sandbox survives the task run"
    );
    assert!(
        releases(&capture).is_empty(),
        "no park was released by the task run: {:?}",
        releases(&capture)
    );
    assert_eq!(
        counted.read(),
        (2, 1, 0, 1),
        "chat built+parked; task built+destroyed"
    );

    rig.run(&resumed(THIRD_RUN, FLEET_ID)).await.unwrap();
    assert_eq!(
        counted.read(),
        (2, 2, 1, 1),
        "next chat run reused the surviving park"
    );

    rig.run(&payload(FOURTH_RUN, OTHER_FLEET)).await.unwrap();
    assert_eq!(
        rig.lessee.parks.fleets().await,
        [af_core::id::Uuid7::parse(OTHER_FLEET).unwrap()],
        "another fleet's chat run still evicts the park"
    );
    assert_eq!(releases(&capture), [released(FLEET_ID, Release::Saturated)]);
}
