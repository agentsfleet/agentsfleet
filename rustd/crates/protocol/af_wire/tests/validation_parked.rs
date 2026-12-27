//! A runner's parked sandboxes on the wire: a beat names them every time,
//! the daemon's answer names its releases every time, a report can name no
//! park, and every entry of the list is an identifier's length.
#![expect(
    clippy::unwrap_used,
    reason = "test target: a body that will not decode is an unmet precondition"
)]

use std::borrow::Cow;

use af_wire::runner::{FLEET_ID_TEXT_BYTES, ParkedFleets};
use garde::Validate as _;

/// A fleet identifier as a runner sends it.
const FLEET: &str = "01890a5d-ac96-774b-bcce-b302099a8058";

fn parked(count: usize, fleet: &str) -> ParkedFleets<'_> {
    ParkedFleets(vec![Cow::Borrowed(fleet); count])
}

#[test]
fn test_every_parked_fleet_is_an_identifiers_length() {
    let short = &FLEET[..FLEET_ID_TEXT_BYTES - 1];
    let long = format!("{FLEET}0");

    parked(1, FLEET).validate().unwrap();
    assert!(parked(1, short).validate().is_err());
    assert!(parked(1, &long).validate().is_err());
    assert!(parked(1, "").validate().is_err());
}

/// The bound garde enforces on a runner's parked list, as a schema publishes
/// it: any number of entries, each exactly an identifier's length.
#[cfg(feature = "openapi")]
fn assert_parked_bounded(body: &str, schema: &serde_json::Value) {
    let bound = |pointer: &str| schema.pointer(pointer).and_then(serde_json::Value::as_u64);
    let entry = u64::try_from(FLEET_ID_TEXT_BYTES).ok();
    assert_eq!(
        bound("/properties/parked/maxItems"),
        None,
        "{body}: {schema}"
    );
    assert_eq!(
        bound("/properties/parked/items/minLength"),
        entry,
        "{body}: {schema}"
    );
    assert_eq!(
        bound("/properties/parked/items/maxLength"),
        entry,
        "{body}: {schema}"
    );
}

/// The heartbeat publishes the same bound it enforces on a runner's parked list.
#[cfg(feature = "openapi")]
#[test]
fn test_the_published_parked_bound_is_the_enforced_one() {
    let beat = serde_json::to_value(
        <af_wire::runner::HeartbeatRequest<'_> as utoipa::PartialSchema>::schema(),
    )
    .unwrap();

    assert_parked_bounded("HeartbeatRequest", &beat);
}
