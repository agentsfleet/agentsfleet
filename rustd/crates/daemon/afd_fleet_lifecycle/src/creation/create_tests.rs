use af_core::id::Uuid7;

use super::{DERIVED_NAME_DIGITS, DERIVED_NAME_PREFIX, derived_name, turn_key};

#[expect(clippy::expect_used, reason = "fixture identifiers are well formed")]
fn id(text: &str) -> Uuid7 {
    Uuid7::parse(text).expect("a canonical identifier")
}

#[test]
fn a_derived_name_is_the_ids_last_twelve_hex_digits() {
    let fleet = id("019a0000-0000-7000-8000-00c0ffee1234");

    let name = derived_name(&fleet);

    assert_eq!(name, "fleet-00c0ffee1234");
    assert_eq!(name.len(), DERIVED_NAME_PREFIX.len() + DERIVED_NAME_DIGITS);
    assert!(af_fleet_runtime::FleetName::parse(&name).is_ok(), "{name}");
}

#[test]
fn two_ids_differing_only_in_their_tail_derive_two_names() {
    let first = derived_name(&id("019a0000-0000-7000-8000-000000000001"));
    let second = derived_name(&id("019a0000-0000-7000-8000-000000000002"));

    assert_ne!(first, second);
}

#[test]
fn the_first_turns_key_is_the_fleet_and_the_operation() {
    let fleet = id("019a0000-0000-7000-8000-000000000001");
    let operation = id("019a0000-0000-7000-8000-000000000002");

    assert_eq!(
        turn_key(&fleet, &operation),
        "019a0000-0000-7000-8000-000000000001:019a0000-0000-7000-8000-000000000002"
    );
}

#[test]
fn a_receipts_fleet_deleted_before_its_read_answers_gone() {
    let missing = super::gone_when_missing(super::ErrorKind::NotFound.into());
    let other = super::gone_when_missing(super::ErrorKind::Replay.into());

    assert_eq!(missing.code(), af_core::error_code::FLEET_GONE);
    assert!(
        matches!(other.kind(), super::ErrorKind::Replay),
        "{other:?}"
    );
}
