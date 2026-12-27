//! The steer verb's stored body a target reads.

#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use crate::turn::{FleetSteerBody, message_of, sender_line};

const SENDER: &str = "0190d5c2-7e1a-7000-8000-00000000f002";
const EVENT: &str = "0190d5c2-7e1a-7000-8000-00000000e001";

/// The stored body puts the sender line first, so every reader of `message`
/// sees who asked and the id to answer with.
#[test]
fn a_fleet_steer_body_leads_with_the_sender_line() {
    let body = FleetSteerBody::new("run the hourly check", SENDER, "chief-of-staff", EVENT);
    let line = sender_line("chief-of-staff", SENDER);
    assert_eq!(body.message, format!("{line}\nrun the hourly check"));
    assert!(line.contains(SENDER) && line.contains("fleet_steer"));
    let stored = serde_json::to_string(&body).expect("the body serializes");
    assert_eq!(message_of(&stored), body.message);
    let read: FleetSteerBody<'_> = serde_json::from_str(&stored).expect("the body reads back");
    assert_eq!(read, body);
}
