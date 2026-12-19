#![expect(
    clippy::expect_used,
    reason = "a timeout completing would violate the parking invariant under test"
)]

use std::collections::BTreeSet;

use af_core::id::Uuid7;
use af_core::test_util::trace::Capture;
use afd_bus::{Subject, test_util};

use super::{Delta, FanIn};

const FLEET: &str = "0195b4ba-8d3a-7000-8abc-000000000001";

#[tokio::test]
async fn a_detached_fan_in_stays_empty_and_debug_hides_transport_details() {
    let mut fan_in = FanIn::new(None);
    let wanted = BTreeSet::from(["fleet-a".to_owned(), "fleet-b".to_owned()]);

    assert_eq!(fan_in.sync_to(&wanted).await.attached, 0);
    assert_eq!(fan_in.fleets(), [] as [String; 0]);
    assert_eq!(format!("{fan_in:?}"), "FanIn { attached: 0, seq: 0, .. }");
}

/// A fleet whose subscription was lost and restored is announced as
/// `catching_up` with nothing counted, like the per-fleet tail.
#[tokio::test]
async fn a_gap_on_one_fleet_is_catching_up_with_nothing_counted() {
    let (bus, server) = test_util::detached().expect("fixture bus");
    let mut fan_in = FanIn::new(Some(bus));
    assert_eq!(
        fan_in
            .sync_to(&BTreeSet::from([FLEET.to_owned()]))
            .await
            .attached,
        1
    );
    let channel = Subject::ThreadItems(Uuid7::parse(FLEET).expect("canonical fleet"));
    server.gap(&channel);

    let frame = fan_in.next_frame().await;
    assert_eq!(frame.kind, crate::frame::KIND_CATCHING_UP);
    assert_eq!(frame.data, r#"{"kind":"catching_up","dropped":0}"#);
}

/// A hub that closes ends each channel's stream but not the connection:
/// the fan-in parks, as it does with nothing attached, rather than
/// ending a tab's stream or spinning on channels that will say nothing.
#[tokio::test]
async fn a_closed_hub_parks_the_fan_in_instead_of_ending_it() {
    let (bus, server) = test_util::detached().expect("fixture bus");
    let mut fan_in = FanIn::new(Some(bus.clone()));
    fan_in.sync_to(&BTreeSet::from([FLEET.to_owned()])).await;
    bus.shutdown().await.expect("fixture shutdown");
    server.publish(
        &Subject::ThreadItems(Uuid7::parse(FLEET).expect("canonical fleet")),
        r#"{"kind":"chunk"}"#,
    );
    tokio::time::timeout(std::time::Duration::from_millis(20), fan_in.next_frame())
        .await
        .expect_err("a closed hub leaves nothing to send and nothing to end");
    assert_eq!(
        fan_in.fleets(),
        [FLEET],
        "the set stays what the caller attached"
    );
}

/// A name that is not a fleet identifier has no channel to attach, so it
/// is skipped and the fleets beside it still attach.
#[tokio::test]
async fn a_name_that_is_no_fleet_identifier_is_skipped() {
    let (bus, server) = test_util::detached().expect("fixture bus");
    let mut fan_in = FanIn::new(Some(bus));

    let delta = fan_in
        .sync_to(&BTreeSet::from([
            "not-a-fleet".to_owned(),
            FLEET.to_owned(),
        ]))
        .await;

    assert_eq!(delta.attached, 1);
    assert_eq!(fan_in.fleets(), [FLEET]);
    let channel = Subject::ThreadItems(Uuid7::parse(FLEET).expect("canonical fleet"));
    assert_eq!(server.readers(&channel), 1);
}

/// A fleet whose subscription the bus refuses is left out of this tick,
/// with the refusal's code in the log, and the next tick tries it again.
#[tokio::test]
async fn a_refused_subscription_is_logged_and_left_for_the_next_tick() {
    let mut fan_in = FanIn::new(Some(test_util::unreachable()));
    let wanted = BTreeSet::from([FLEET.to_owned()]);
    let capture = Capture::install();

    let delta = fan_in.sync_to(&wanted).await;

    assert_eq!(delta, Delta::default(), "nothing attached");
    assert_eq!(fan_in.fleets(), [] as [String; 0]);
    let refused = capture.only("sse_subscription_unavailable");
    assert_eq!(refused.level, tracing::Level::WARN);
    assert_eq!(
        refused.field("error_code"),
        Some(af_core::error_code::INTERNAL_OPERATION_FAILED.as_str())
    );
    assert_eq!(refused.field("reason"), Some("backend"));
    fan_in.sync_to(&wanted).await;
    assert_eq!(
        capture
            .events()
            .iter()
            .filter(|event| event.field("event") == Some("sse_subscription_unavailable"))
            .count(),
        2,
        "a fleet left unattached is tried again on the next tick"
    );
}

#[tokio::test]
async fn an_empty_fan_in_parks_instead_of_spinning_or_ending() {
    let mut fan_in = FanIn::new(None);
    tokio::time::timeout(std::time::Duration::from_millis(1), fan_in.next_frame())
        .await
        .expect_err("an empty fan-in must remain pending");
}
