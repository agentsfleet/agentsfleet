//! The refusal order `decide` names, one fact set at a time.

use afd_state::FleetStatus;

use super::{Answer, Bound, decide};
use crate::Error;

type Outcome = Result<(), Box<dyn std::error::Error>>;

/// The refusal `decide` raises for `answer`, or a failed test when it admits.
fn refusal(answer: &Answer, bound: Bound) -> Result<Error, Box<dyn std::error::Error>> {
    decide(answer, bound)
        .err()
        .ok_or_else(|| "the answer was admitted, not refused".into())
}

/// An answer for a found, active fleet with no stored row.
fn open() -> Answer {
    Answer {
        fleet_found: true,
        status: Some(FleetStatus::Active.as_str().to_owned()),
        uploads_valid: true,
        inserted: false,
        id: None,
        digest: None,
        fleet: None,
        created_at: None,
        cancelled_any_count: 0,
        cancelled_sender_count: 0,
        closed_gates: Vec::new(),
        closed_gate_turns: Vec::new(),
        pending_approvals: 0,
    }
}

/// The same answer carrying a stored row.
fn stored(mut answer: Answer, inserted: bool) -> Answer {
    answer.inserted = inserted;
    answer.id = Some(afd_db::test_util::mint_id());
    answer.digest = Some("digest".to_owned());
    answer.fleet = Some(afd_db::test_util::mint_id());
    answer.created_at = Some(jiff::Timestamp::UNIX_EPOCH.into());
    answer
}

const RUNNABLE_OPEN: Bound = Bound {
    runnable: Some(FleetStatus::Active),
    ceiling_open: true,
    limit: 10,
};

const RUNNABLE_CLOSED: Bound = Bound {
    ceiling_open: false,
    ..RUNNABLE_OPEN
};

fn archived(mut answer: Answer) -> Answer {
    answer.status = Some(FleetStatus::Archived.as_str().to_owned());
    answer
}

#[test]
fn verdict_names_the_first_refusal_in_order() -> Outcome {
    let mut absent = stored(open(), false);
    absent.fleet_found = false;
    assert!(refusal(&absent, RUNNABLE_OPEN)?.is_fleet_absent());

    let repeat = decide(&stored(archived(open()), false), RUNNABLE_CLOSED)?;
    assert!(
        !repeat.inserted,
        "a stored row on an archived fleet answers the repeat"
    );

    assert_eq!(
        refusal(&archived(open()), RUNNABLE_CLOSED)?.not_runnable(),
        Some(FleetStatus::Archived),
        "a status refusal comes before the ceiling"
    );

    let mut bad_upload = open();
    bad_upload.uploads_valid = false;
    assert!(
        refusal(&bad_upload, RUNNABLE_CLOSED)?.is_invalid_upload(),
        "an unstored or foreign upload is refused before the ceiling"
    );

    assert!(refusal(&open(), RUNNABLE_CLOSED)?.is_over_capacity());

    assert!(decide(&stored(open(), true), RUNNABLE_OPEN)?.inserted);
    Ok(())
}

#[test]
fn an_unbound_status_admits_an_archived_fleet() -> Outcome {
    let unbound = Bound {
        runnable: None,
        ..RUNNABLE_OPEN
    };
    assert!(decide(&archived(stored(open(), true)), unbound)?.inserted);
    Ok(())
}

#[test]
fn an_unknown_status_or_a_missing_row_is_unreadable() -> Outcome {
    let mut unknown = open();
    unknown.status = Some("draining".to_owned());
    assert_eq!(
        refusal(&unknown, RUNNABLE_OPEN)?.code(),
        af_core::error_code::INTERNAL_DB_QUERY
    );

    assert_eq!(
        refusal(&open(), RUNNABLE_OPEN)?.code(),
        af_core::error_code::INTERNAL_DB_QUERY,
        "open gates that wrote no row are a broken answer, never an accept"
    );
    Ok(())
}
