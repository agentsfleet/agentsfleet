//! The steer verb's stored body a target reads.

#![expect(
    clippy::expect_used,
    reason = "test target: an unmet precondition should fail the test loudly"
)]

use super::{FleetSteerAccepted, FleetSteerRequest};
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
    assert_eq!(read.exchange, Vec::<String>::new());
    let fields = serde_json::to_value(&read).expect("the stored fields serialize");
    assert_eq!(fields.get("exchange"), None);
}

#[test]
fn a_steer_keeps_exchange_history_out_of_the_message() {
    let mut body = FleetSteerBody::new("the check passed", SENDER, "chief-of-staff", EVENT);
    body.exchange = vec!["newest".to_owned(), "previous".to_owned()];
    let stored = serde_json::to_string(&body).expect("the stored steer serializes");
    let read: FleetSteerBody<'_> = serde_json::from_str(&stored).expect("the body reads back");
    assert_eq!(read.exchange, ["newest", "previous"]);
    assert_eq!(message_of(&stored), body.message);
    assert!(!body.message.contains("newest"));
}

#[test]
fn an_admission_names_its_event_and_replay_status() {
    let receipt = FleetSteerAccepted::Admitted {
        turn_id: EVENT.into(),
        replayed: false,
    };
    assert_eq!(
        serde_json::to_value(receipt).expect("the receipt serializes"),
        serde_json::json!({"disposition": "admitted", "turn_id": EVENT, "replayed": false})
    );
}

#[test]
fn quiet_receipts_have_no_turn_or_replay_fields() {
    for (receipt, expected) in [
        (FleetSteerAccepted::Acknowledged, "acknowledged"),
        (FleetSteerAccepted::Unchanged, "unchanged"),
    ] {
        let stored = serde_json::to_value(receipt).expect("the receipt serializes");
        assert_eq!(stored, serde_json::json!({"disposition": expected}));
    }
}

#[test]
fn a_steer_requires_a_known_intent() {
    for invalid in [
        serde_json::json!({"fencing_token": 1, "fleet_id": SENDER, "text": "hi"}),
        serde_json::json!({"fencing_token": 1, "fleet_id": SENDER, "text": "hi", "intent": "ping"}),
    ] {
        let raw = invalid.to_string();
        let error = serde_json::from_str::<FleetSteerRequest<'_>>(&raw)
            .expect_err("missing or unknown intent cannot wake a fleet");
        assert_eq!(error.classify(), serde_json::error::Category::Data);
        assert!(
            error.to_string().contains("intent") || error.to_string().contains("ping"),
            "{error}"
        );
    }
}
