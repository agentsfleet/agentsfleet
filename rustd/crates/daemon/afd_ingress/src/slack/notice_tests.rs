//! Each notice kind's fixed text.
#![expect(clippy::expect_used, reason = "tests assert by panicking")]

use af_core::id::Uuid7;

use super::{Notice, Subscriber, notice_text};

fn subscriber(name: &str, id: &str) -> Subscriber {
    Subscriber {
        fleet: Uuid7::parse(id).expect("a fleet id"),
        workspace: Uuid7::parse("0199a0b0-0000-7000-8000-000000000099").expect("a workspace id"),
        name: name.to_owned(),
        runnable: true,
    }
}

#[test]
fn each_notice_kind_owes_one_fixed_text() {
    let responder = subscriber("ci-responder", "0199a0b0-0000-7000-8000-000000000001");
    let repairer = subscriber("ci-repairer", "0199a0b0-0000-7000-8000-000000000002");
    let both = vec![&responder, &repairer];

    for (notice, next_step) in [
        (
            Notice::Ambiguous {
                fleets: both.clone(),
            },
            "exact name",
        ),
        (
            Notice::Choose {
                fleets: both.clone(),
            },
            "Start your message with the name",
        ),
    ] {
        let text = notice_text(&notice);
        assert!(text.contains("ci-responder, ci-repairer"), "{text}");
        assert!(text.contains(next_step), "{text}");
    }

    let archived = notice_text(&Notice::Archived { fleet: &repairer });
    assert!(
        archived.starts_with("ci-repairer is archived"),
        "{archived}"
    );
    assert!(
        !archived.contains("agentsfleet fleet"),
        "an archived fleet has no command that brings it back: {archived}"
    );
}
