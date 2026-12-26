//! Subscriber decoding from rows, with no datastore.
#![expect(clippy::expect_used, reason = "tests assert by panicking")]

use af_core::id::Uuid7;
use afd_state::FleetStatus;

use super::{Subscriber, subscribed};

const FLEET: &str = "019feca5-bc9b-72e8-b71f-e2714f6b0120";

fn fleet() -> Uuid7 {
    Uuid7::parse(FLEET).expect("a v7 id")
}

#[test]
fn subscriber_carries_name_and_runnable_status() {
    let active = subscribed(fleet(), fleet(), "responder", FleetStatus::Active.as_str())
        .expect("a readable row");
    assert_eq!(
        active,
        Subscriber {
            fleet: fleet(),
            workspace: fleet(),
            name: "responder".to_owned(),
            runnable: true,
        }
    );

    let archived = subscribed(fleet(), fleet(), "repairer", FleetStatus::Archived.as_str())
        .expect("a readable row");
    assert!(!archived.runnable);
}

#[test]
fn unreadable_status_is_refused() {
    let _ = subscribed(fleet(), fleet(), "incident", "installing")
        .expect_err("unknown status is refused");
}
