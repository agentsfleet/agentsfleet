//! Force retirement after capacity reservation, before job publication.
#![expect(
    clippy::expect_used,
    reason = "a failed test precondition must stop the test"
)]

use super::*;
use crate::delivery::{Claimed, Outgoing};
use crate::lanes::LANE_DEPTH;
use af_core::id::Uuid7;

pub(crate) mod capacity;

/// A canonical identifier from fixed text.
fn id(text: &str) -> Uuid7 {
    Uuid7::parse(text).expect("a fixture identifier is a canonical UUIDv7")
}

/// The event job `number` answers, which is how a test tells the jobs apart.
fn answer(number: impl std::fmt::LowerHex) -> Uuid7 {
    id(&format!("0199a0b0-0000-7000-8000-{number:012x}"))
}

/// Every job here shares one workspace and fleet, so one destination.
fn job(number: u32) -> Job {
    Box::new(Claimed {
        id: afd_db::test_util::mint_id(),
        token: Uuid7::parse("0195b4ba-8d3a-7000-8abc-0000000000ff").expect("a fixture token"),
        outgoing: Outgoing {
            provider: "slack".to_owned(),
            destination: "thread".to_owned(),
            tenant_id: id("0199a0b0-0001-7000-8000-000000000001"),
            workspace_id: id("0199a0b0-0001-7000-8000-000000000001"),
            fleet_id: id("0199a0b0-0001-7000-8000-000000000002"),
            turn_id: answer(number),
            answer: format!("answer {number}"),
        },
    })
}

#[test]
fn a_current_lane_receives_a_reserved_job_once() {
    let lanes = DashMap::new();
    let first = job(1);
    let destination = Destination::of(&first);
    let (sender, mut receiver) = mpsc::channel(LANE_DEPTH);
    lanes.insert(destination.clone(), sender.clone());
    let permit = sender.try_reserve().expect("an empty lane has capacity");

    publish(&lanes, &destination, &sender, permit, first).expect("the lane is current");

    assert_eq!(
        receiver
            .try_recv()
            .expect("the job reached its lane")
            .outgoing
            .turn_id,
        answer(1)
    );
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
}

#[test]
fn a_reserved_job_survives_removal_of_its_lane() {
    let lanes = DashMap::new();
    let first = job(1);
    let destination = Destination::of(&first);
    let (sender, mut receiver) = mpsc::channel(LANE_DEPTH);
    lanes.insert(destination.clone(), sender.clone());
    let permit = sender.try_reserve().expect("an empty lane has capacity");
    receiver.close();
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
    lanes.remove(&destination);
    drop(receiver);

    let returned = publish(&lanes, &destination, &sender, permit, first)
        .expect_err("retirement must return the job rather than discard it")
        .0;
    assert_eq!(returned.outgoing.turn_id, answer(1));
    let (fresh, mut receiver) = mpsc::channel(LANE_DEPTH);
    lanes.insert(destination.clone(), fresh.clone());
    let permit = fresh.try_reserve().expect("the fresh lane has capacity");
    publish(&lanes, &destination, &fresh, permit, returned).expect("retry uses the fresh lane");
    let permit = fresh
        .try_reserve()
        .expect("the fresh lane has more capacity");
    publish(&lanes, &destination, &fresh, permit, job(2)).expect("the next job queues behind it");

    assert_eq!(
        receiver
            .try_recv()
            .expect("the first job survived")
            .outgoing
            .turn_id,
        answer(1)
    );
    assert_eq!(
        receiver
            .try_recv()
            .expect("the second job follows it")
            .outgoing
            .turn_id,
        answer(2)
    );
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
}

#[test]
fn a_reserved_job_cannot_publish_to_a_replaced_lane() {
    let lanes = DashMap::new();
    let first = job(1);
    let destination = Destination::of(&first);
    let (sender, mut receiver) = mpsc::channel(LANE_DEPTH);
    lanes.insert(destination.clone(), sender.clone());
    let permit = sender.try_reserve().expect("an empty lane has capacity");
    receiver.close();
    drop(receiver);
    let (fresh, mut receiver) = mpsc::channel(LANE_DEPTH);
    lanes.insert(destination.clone(), fresh.clone());

    let returned = publish(&lanes, &destination, &sender, permit, first)
        .expect_err("a stale permit must not accept the job")
        .0;
    assert_eq!(returned.outgoing.turn_id, answer(1));
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
    let permit = fresh.try_reserve().expect("the replacement has capacity");
    publish(&lanes, &destination, &fresh, permit, returned).expect("retry reaches the replacement");

    assert_eq!(
        receiver
            .try_recv()
            .expect("the job arrived once")
            .outgoing
            .turn_id,
        answer(1)
    );
    assert!(matches!(
        receiver.try_recv(),
        Err(mpsc::error::TryRecvError::Empty)
    ));
}
